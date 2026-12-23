//! Version adapters: every chunk layout since 1.12 becomes one `Chunk`.
use crate::blocks::{self, Block, Registry, Rgb};
use crate::nbt::{self, Nbt};
use anyhow::{Context, Result};
use std::sync::Arc;

/// First DataVersion (20w17a, 1.16) in which palette indices no longer span longs.
const PADDED_SINCE: i64 = 2529;

pub struct Section {
    pub palette: Vec<Arc<Block>>,
    /// yzx order.
    pub blocks: Box<[u16; 4096]>,
    /// Biome palette index per 4×4×4 cell (64 entries) or, since 26.x, per block (4096).
    biomes: Option<Vec<u8>>,
    tints: Vec<(Rgb, Rgb)>,
}

pub struct Chunk {
    pub min_section: i32,
    pub sections: Vec<Option<Section>>,
    flat_biomes: Option<Vec<(Rgb, Rgb)>>,
}

fn unpack(data: &[i64], bits: usize, padded: bool, n: usize) -> Option<Vec<u16>> {
    let mask = (1u64 << bits) - 1;
    let mut out = Vec::with_capacity(n);
    if padded {
        let per = 64 / bits;
        if data.len() < n.div_ceil(per) {
            return None;
        }
        for i in 0..n {
            out.push(((data[i / per] as u64 >> (i % per * bits)) & mask) as u16);
        }
    } else {
        if data.len() * 64 < n * bits {
            return None;
        }
        for i in 0..n {
            let (w, o) = (i * bits / 64, i * bits % 64);
            let mut v = data[w] as u64 >> o;
            if o + bits > 64 {
                v |= (data[w + 1] as u64) << (64 - o);
            }
            out.push((v & mask) as u16);
        }
    }
    Some(out)
}

fn bits_for(len: usize, min: usize) -> usize {
    ((usize::BITS - len.saturating_sub(1).leading_zeros()) as usize).max(min)
}

/// Palette entry: `{Name, Properties}` until 1.21, plain text such as `minecraft:oak_log[axis=y]` in 26.x.
fn block_name(p: &Nbt) -> &str {
    let n = p.str().or_else(|| p.get("Name").or(p.get("name")).or(p.get("")).and_then(Nbt::str)).unwrap_or("minecraft:air");
    n.split('[').next().unwrap_or(n)
}

impl Chunk {
    /// `Ok(None)`: the chunk exists but has not finished generating.
    pub fn parse(raw: &[u8], reg: &Registry) -> Result<Option<Chunk>> {
        let root = nbt::parse(raw)?;
        let version = root.get("DataVersion").and_then(Nbt::i64).unwrap_or(0);
        let level = root.get("Level").unwrap_or(&root);
        if let Some(s) = level.get("Status").or(level.get("status")).and_then(Nbt::str) {
            let s = s.trim_start_matches("minecraft:");
            if !["full", "fullchunk", "postprocessed", "spawn", "light", "initialize_light", "heightmaps", "mobs_spawned", "finalized"].contains(&s) {
                return Ok(None);
            }
        }
        let secs = level.get("sections").or(level.get("Sections")).map(Nbt::list).unwrap_or(&[]);
        let mut parsed: Vec<(i32, Section)> = vec![];
        for s in secs {
            let Some(y) = s.get("Y").and_then(Nbt::i64) else { continue };
            if !(-128..=127).contains(&y) {
                continue;
            }
            if let Some(sec) = Self::section(s, version, reg)? {
                parsed.push((y as i32, sec));
            }
        }
        let min = parsed.iter().map(|s| s.0).min().unwrap_or(0);
        let max = parsed.iter().map(|s| s.0).max().unwrap_or(0);
        let mut sections: Vec<Option<Section>> = (min..=max).map(|_| None).collect();
        for (y, s) in parsed {
            sections[(y - min) as usize] = Some(s);
        }
        let flat_biomes = match level.get("Biomes") {
            Some(Nbt::Bytes(b)) if b.len() >= 256 => Some(b[..256].iter().map(|b| *b as i32).collect::<Vec<_>>()),
            Some(Nbt::Ints(b)) if b.len() == 256 => Some(b.clone()),
            // 1.15–1.17: 4×4×4 cells. The y=64 layer is representative for surface tinting.
            Some(Nbt::Ints(b)) if b.len() >= 1024 => Some((0..256).map(|i| b[16 * 16 + (i / 16 / 4) * 4 + (i % 16) / 4]).collect()),
            _ => None,
        }
        .map(|v| v.into_iter().map(|i| blocks::biome_tint(blocks::legacy_biome(i))).collect());
        Ok(Some(Chunk { min_section: min, sections, flat_biomes }))
    }

    fn section(s: &Nbt, version: i64, reg: &Registry) -> Result<Option<Section>> {
        // 1.12: numeric ids.
        if let Some(ids) = s.get("Blocks").and_then(Nbt::bytes) {
            let data = s.get("Data").and_then(Nbt::bytes).context("section without Data")?;
            let add = s.get("Add").and_then(Nbt::bytes);
            if ids.len() != 4096 || data.len() != 2048 || add.is_some_and(|a| a.len() != 2048) {
                anyhow::bail!("bad legacy section");
            }
            let nib = |a: &[u8], i: usize| (a[i / 2] >> (4 * (i & 1))) & 15;
            let mut seen = std::collections::HashMap::new();
            let mut palette = vec![];
            let mut out = Box::new([0u16; 4096]);
            for i in 0..4096 {
                let id = ids[i] as u16 | add.map_or(0, |a| (nib(a, i) as u16) << 8);
                let d = nib(data, i);
                out[i] = *seen.entry((id, d)).or_insert_with(|| {
                    palette.push(reg.get(&blocks::legacy_name(id, d)));
                    palette.len() as u16 - 1
                });
            }
            return Ok(Some(Section { palette, blocks: out, biomes: None, tints: vec![] }));
        }
        let (pal, data) = match s.get("block_states") {
            Some(b) => (b.get("palette"), b.get("data")),
            None => (s.get("Palette"), s.get("BlockStates")),
        };
        let Some(pal) = pal.map(Nbt::list).filter(|p| !p.is_empty()) else { return Ok(None) };
        let palette: Vec<_> = pal.iter().map(|p| reg.get(block_name(p))).collect();
        let mut out = Box::new([0u16; 4096]);
        if let Some(d) = data.and_then(Nbt::longs).filter(|d| !d.is_empty() && palette.len() > 1) {
            let v = unpack(d, bits_for(palette.len(), 4), version >= PADDED_SINCE, 4096).context("truncated block data")?;
            for (o, i) in out.iter_mut().zip(v) {
                if i as usize >= palette.len() {
                    anyhow::bail!("palette index out of range");
                }
                *o = i;
            }
        }
        let (mut biomes, mut tints) = (None, vec![]);
        if let Some(b) = s.get("biomes") {
            let p = b.get("palette").map(Nbt::list).unwrap_or(&[]);
            tints = p.iter().map(|n| blocks::biome_tint(n.str().unwrap_or(""))).collect();
            if !tints.is_empty() {
                let bits = bits_for(tints.len(), 1);
                let v = match b.get("data").and_then(Nbt::longs) {
                    Some(d) if tints.len() > 1 => unpack(d, bits, true, if d.len() >= 4096usize.div_ceil(64 / bits) { 4096 } else { 64 }),
                    _ => Some(vec![0; 64]),
                };
                let last = tints.len() - 1;
                biomes = v.map(|v| v.into_iter().map(|i| (i as usize).min(last).min(255) as u8).collect());
            }
        }
        Ok(Some(Section { palette, blocks: out, biomes, tints }))
    }

    pub fn max_y(&self) -> i32 {
        (self.min_section + self.sections.len() as i32) * 16 - 1
    }
    pub fn min_y(&self) -> i32 {
        self.min_section * 16
    }
    /// `x`, `z` are chunk-local; None is air or outside the world.
    pub fn block(&self, x: usize, y: i32, z: usize) -> Option<&Arc<Block>> {
        let i = (y >> 4) - self.min_section;
        let s = self.sections.get(usize::try_from(i).ok()?)?.as_ref()?;
        s.palette.get(s.blocks[(y & 15) as usize * 256 + z * 16 + x] as usize)
    }
    pub fn color(&self, b: &Block, x: usize, y: i32, z: usize) -> Rgb {
        if b.tint == blocks::Tint::None {
            return b.rgb;
        }
        let sec = usize::try_from((y >> 4) - self.min_section).ok().and_then(|i| self.sections.get(i)?.as_ref());
        let (g, f) = sec
            .and_then(|s| s.biomes.as_ref().map(|b| {
                let y = (y & 15) as usize;
                s.tints[b[if b.len() == 4096 { y * 256 + z * 16 + x } else { y / 4 * 16 + z / 4 * 4 + x / 4 }] as usize]
            }))
            .or_else(|| self.flat_biomes.as_ref().map(|b| b[z * 16 + x]))
            .unwrap_or_else(|| blocks::biome_tint("plains"));
        blocks::multiply(b.rgb, if b.tint == blocks::Tint::Grass { g } else { f })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unpack_both_layouts() {
        // 5-bit values 0..: spanning vs padded.
        let vals: Vec<u16> = (0..64).map(|i| i % 32).collect();
        let mut span = vec![0u64; 5];
        let mut pad = vec![0u64; 6];
        for (i, v) in vals.iter().enumerate() {
            let (w, o) = (i * 5 / 64, i * 5 % 64);
            span[w] |= (*v as u64) << o;
            if o + 5 > 64 {
                span[w + 1] |= (*v as u64) >> (64 - o);
            }
            pad[i / 12] |= (*v as u64) << (i % 12 * 5);
        }
        let c = |v: Vec<u64>| v.into_iter().map(|x| x as i64).collect::<Vec<_>>();
        assert_eq!(unpack(&c(span), 5, false, 64).unwrap(), vals);
        assert_eq!(unpack(&c(pad), 5, true, 64).unwrap(), vals);
        assert!(unpack(&[0], 5, true, 64).is_none());
    }
    #[test]
    fn bit_widths() {
        assert_eq!([1, 2, 16, 17, 33].map(|n| bits_for(n, 4)), [4, 4, 4, 5, 6]);
        assert_eq!([1, 2, 3, 5].map(|n| bits_for(n, 1)), [1, 1, 2, 3]);
    }
}
