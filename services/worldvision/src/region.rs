//! Anvil region container. Files are opened read-only and never modified.
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAX_CHUNK: u64 = 64 << 20;

pub struct Header {
    pub locations: [u32; 1024],
    pub stamps: [u32; 1024],
}

pub fn parse_header(b: &[u8]) -> Option<Header> {
    if b.len() < 8192 {
        return None;
    }
    let mut h = Header { locations: [0; 1024], stamps: [0; 1024] };
    for i in 0..1024 {
        h.locations[i] = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        h.stamps[i] = u32::from_be_bytes(b[4096 + i * 4..4100 + i * 4].try_into().unwrap());
    }
    Some(h)
}

/// Whole region file, re-read if the server wrote to it meanwhile. Torn chunks that
/// still slip through are caught by the zlib checksum when decoding.
pub fn read_stable(path: &Path) -> Result<Vec<u8>> {
    let mut data = vec![];
    for _ in 0..3 {
        let a = std::fs::metadata(path)?;
        data = std::fs::read(path)?;
        let b = std::fs::metadata(path)?;
        if a.modified().ok() == b.modified().ok() && a.len() == b.len() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(data)
}

/// `payload` starts at the chunk's 4-byte length field.
fn decode(payload: &[u8], external: impl Fn() -> std::path::PathBuf) -> Result<Vec<u8>> {
    if payload.len() < 5 {
        bail!("truncated chunk");
    }
    let len = u32::from_be_bytes(payload[..4].try_into().unwrap()) as usize;
    if len == 0 || len + 4 > payload.len() {
        bail!("bad chunk length");
    }
    let kind = payload[4];
    let ext;
    let body: &[u8] = if kind & 0x80 != 0 {
        ext = std::fs::read(external()).context("external chunk")?;
        &ext
    } else {
        &payload[5..4 + len]
    };
    let mut out = Vec::with_capacity(body.len() * 8);
    match kind & 0x7f {
        1 => flate2::read::GzDecoder::new(body).take(MAX_CHUNK).read_to_end(&mut out)?,
        2 => flate2::read::ZlibDecoder::new(body).take(MAX_CHUNK).read_to_end(&mut out)?,
        3 => {
            out.extend(body);
            0
        }
        4 => {
            lz4_java(body, &mut out)?;
            0
        }
        k => bail!("unsupported chunk compression {k}"),
    };
    Ok(out)
}

/// lz4-java's LZ4BlockOutputStream framing, used with region-file-compression=lz4.
fn lz4_java(mut b: &[u8], out: &mut Vec<u8>) -> Result<()> {
    while b.len() >= 21 {
        if &b[..8] != b"LZ4Block" {
            bail!("bad LZ4 frame");
        }
        let method = b[8] & 0xf0;
        let clen = u32::from_le_bytes(b[9..13].try_into().unwrap()) as usize;
        let dlen = u32::from_le_bytes(b[13..17].try_into().unwrap()) as usize;
        b = &b[21..];
        if clen == 0 {
            break;
        }
        if clen > b.len() || (out.len() + dlen) as u64 > MAX_CHUNK {
            bail!("bad LZ4 block size");
        }
        if method == 0x10 {
            out.extend(&b[..clen]);
        } else {
            out.extend(lz4_flex::block::decompress(&b[..clen], dlen)?);
        }
        b = &b[clen..];
    }
    Ok(())
}

pub fn chunk_from_bytes(file: &[u8], h: &Header, i: usize, dir: &Path, rx: i32, rz: i32) -> Result<Vec<u8>> {
    let off = (h.locations[i] >> 8) as usize * 4096;
    let Some(p) = file.get(off..).filter(|_| off >= 8192) else { bail!("chunk outside file") };
    decode(p, || mcc(dir, rx, rz, i))
}

fn mcc(dir: &Path, rx: i32, rz: i32, i: usize) -> std::path::PathBuf {
    dir.join(format!("c.{}.{}.mcc", rx * 32 + (i % 32) as i32, rz * 32 + (i / 32) as i32))
}

/// Decompressed NBT of one chunk, or None if it was never generated.
pub fn read_chunk(dir: &Path, cx: i32, cz: i32) -> Result<Option<Vec<u8>>> {
    let (rx, rz) = (cx >> 5, cz >> 5);
    let i = ((cz & 31) * 32 + (cx & 31)) as usize;
    let mut f = match File::open(dir.join(format!("r.{rx}.{rz}.mca"))) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    for attempt in 0.. {
        let mut loc = [0; 4];
        f.seek(SeekFrom::Start(i as u64 * 4))?;
        if f.read_exact(&mut loc).is_err() {
            return Ok(None);
        }
        let loc = u32::from_be_bytes(loc);
        if loc == 0 {
            return Ok(None);
        }
        let mut buf = vec![];
        f.seek(SeekFrom::Start((loc >> 8) as u64 * 4096))?;
        (&mut f).take((loc & 0xff) as u64 * 4096).read_to_end(&mut buf)?;
        match decode(&buf, || mcc(dir, rx, rz, i)) {
            Ok(v) => return Ok(Some(v)),
            Err(e) if attempt >= 2 => return Err(e),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(30)),
        }
    }
    unreachable!()
}
