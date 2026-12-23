//! Per-region surface cache and tile images.
use crate::blocks::{Kind, Registry, Rgb};
use crate::chunk::Chunk;
use crate::region;
use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::path::Path;

pub const SIZE: usize = 512;
/// Height value of a column that was never generated.
pub const EMPTY: i16 = i16::MIN;
const MAGIC: &[u8; 4] = b"ZRC1";

/// Unshaded surface of one 512×512 region: enough for tiles, relief and distant 3D terrain.
#[derive(Clone)]
pub struct Surface {
    pub stamps: Vec<u32>,
    pub height: Vec<i16>,
    pub rgb: Vec<Rgb>,
}

impl Default for Surface {
    fn default() -> Self {
        Self { stamps: vec![0; 1024], height: vec![EMPTY; SIZE * SIZE], rgb: vec![[0; 3]; SIZE * SIZE] }
    }
}

impl Surface {
    pub fn load(path: &Path) -> Result<Self> {
        let mut raw = vec![];
        flate2::read::ZlibDecoder::new(std::fs::File::open(path)?).read_to_end(&mut raw)?;
        let n = SIZE * SIZE;
        if raw.len() != 4 + 4096 + n * 5 || &raw[..4] != MAGIC {
            bail!("stale cache format");
        }
        let (st, rest) = raw[4..].split_at(4096);
        let (h, c) = rest.split_at(n * 2);
        Ok(Self {
            stamps: st.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect(),
            height: h.chunks_exact(2).map(|b| i16::from_le_bytes(b.try_into().unwrap())).collect(),
            rgb: c.chunks_exact(3).map(|b| b.try_into().unwrap()).collect(),
        })
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut raw = Vec::with_capacity(4100 + SIZE * SIZE * 5);
        raw.extend(MAGIC);
        self.stamps.iter().for_each(|v| raw.extend(v.to_le_bytes()));
        self.height.iter().for_each(|v| raw.extend(v.to_le_bytes()));
        self.rgb.iter().for_each(|v| raw.extend(v));
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
        z.write_all(&raw)?;
        write_atomic(path, &z.finish()?)
    }

    /// Re-render only chunks whose region timestamp changed. Returns how many did.
    /// A chunk that cannot be read keeps its previous pixels and is retried next time.
    pub fn update(&mut self, dir: &Path, rx: i32, rz: i32, reg: &Registry, ceiling: bool) -> Result<usize> {
        let file = region::read_stable(&dir.join(format!("r.{rx}.{rz}.mca")))?;
        let Some(head) = region::parse_header(&file) else { return Ok(0) };
        let mut changed = 0;
        for i in 0..1024 {
            if head.locations[i] == 0 {
                // Chunk deleted (e.g. trimmed world): it is unexplored again.
                if self.stamps[i] != 0 {
                    self.clear(i);
                    changed += 1;
                }
                continue;
            }
            // Timestamp 0 with data present does occur in converted worlds.
            let stamp = head.stamps[i].max(1);
            if stamp == self.stamps[i] {
                continue;
            }
            let parsed = region::chunk_from_bytes(&file, &head, i, dir, rx, rz).and_then(|raw| Chunk::parse(&raw, reg));
            match parsed {
                Ok(Some(c)) => {
                    self.draw(i, &c, ceiling);
                    self.stamps[i] = stamp;
                    changed += 1;
                }
                Ok(None) => self.stamps[i] = stamp,
                Err(e) => tracing::debug!("chunk {i} in r.{rx}.{rz}: {e:#}"),
            }
        }
        Ok(changed)
    }

    fn clear(&mut self, i: usize) {
        for z in 0..16 {
            for x in 0..16 {
                self.height[(i / 32 * 16 + z) * SIZE + i % 32 * 16 + x] = EMPTY;
            }
        }
        self.stamps[i] = 0;
    }

    fn draw(&mut self, i: usize, c: &Chunk, ceiling: bool) {
        for z in 0..16 {
            for x in 0..16 {
                let p = (i / 32 * 16 + z) * SIZE + i % 32 * 16 + x;
                match surface(c, x, z, ceiling) {
                    Some((y, rgb)) => {
                        self.height[p] = y as i16;
                        self.rgb[p] = rgb;
                    }
                    // A generated but empty column (End void) stays transparent.
                    None => self.height[p] = EMPTY,
                }
            }
        }
    }

    /// Relief-shaded RGBA image; ungenerated terrain is transparent.
    pub fn image(&self) -> Vec<u8> {
        let mut out = vec![0; SIZE * SIZE * 4];
        for z in 0..SIZE {
            for x in 0..SIZE {
                let p = z * SIZE + x;
                let h = self.height[p];
                if h == EMPTY {
                    continue;
                }
                let at = |q: usize| if self.height[q] == EMPTY { h } else { self.height[q] };
                let north = if z > 0 { h - at(p - SIZE) } else { at(p + SIZE) - h };
                let west = if x > 0 { h - at(p - 1) } else { at(p + 1) - h };
                let k = 1.0 + (north as f32 * 0.07 + west as f32 * 0.04).clamp(-0.3, 0.22);
                for c in 0..3 {
                    out[p * 4 + c] = (self.rgb[p][c] as f32 * k).clamp(0.0, 255.0) as u8;
                }
                out[p * 4 + 3] = 255;
            }
        }
        out
    }
}

/// Highest visible block of a column and its colour. With a ceiling (Nether), looks below the roof.
fn surface(c: &Chunk, x: usize, z: usize, ceiling: bool) -> Option<(i32, Rgb)> {
    let min = c.min_y();
    let mut y = c.max_y();
    if ceiling {
        y = y.min(126);
        let roof = y;
        while y >= min && c.block(x, y, z).is_some_and(|b| b.kind != Kind::Air) {
            y -= 1;
        }
        if y < min {
            y = roof;
        }
    }
    let mut water = None;
    while y >= min {
        // Skip whole empty sections quickly.
        let sec = ((y >> 4) - c.min_section) as usize;
        match c.sections.get(sec).and_then(|s| s.as_ref()) {
            None => {
                y = (y & !15) - 1;
                continue;
            }
            Some(s) if s.palette.len() == 1 && s.palette[0].kind == Kind::Air => {
                y = (y & !15) - 1;
                continue;
            }
            _ => {}
        }
        if let Some(b) = c.block(x, y, z) {
            match b.kind {
                Kind::Air | Kind::Thin => {}
                Kind::Water => {
                    water.get_or_insert(y);
                }
                Kind::Solid => {
                    let rgb = c.color(b, x, y, z);
                    return Some(match water {
                        None => (y, rgb),
                        Some(top) => (top, underwater(rgb, top - y)),
                    });
                }
            }
        }
        y -= 1;
    }
    water.map(|top| (top, underwater([20, 30, 60], 30)))
}

pub fn underwater(floor: Rgb, depth: i32) -> Rgb {
    let a = (0.45 + depth as f32 * 0.045).min(0.92);
    let dark = 1.0 - (depth as f32 * 0.012).min(0.4);
    let w = [48.0, 92.0, 190.0];
    std::array::from_fn(|i| (floor[i] as f32 * (1.0 - a) + w[i] * dark * a) as u8)
}

pub fn encode_png(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    e.write_header()?.write_image_data(rgba)?;
    Ok(out)
}

pub fn decode_png(b: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    let mut d = png::Decoder::new(b);
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let i = r.next_frame(&mut buf)?;
    buf.truncate(i.buffer_size());
    if i.color_type == png::ColorType::GrayscaleAlpha {
        buf = buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect();
    }
    Ok((i.width as usize, i.height as usize, buf))
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("no parent")?)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
