//! Terrain meshes for the 3D explorer.
//!
//! Wire format (little-endian): "ZMF1", u32 quads, i32 origin x, i32 origin z, u32 scale,
//! then 4 vertices per quad of {u8 x, u8 z, i16 y, u8 r, u8 g, u8 b, u8 255}.
//! World x = origin + x * scale. Quads wind counter-clockwise seen from outside.
use crate::blocks::{Kind, Registry, Rgb};
use crate::chunk::Chunk;
use crate::render::{underwater, EMPTY};
use std::collections::HashMap;

pub const TILE: usize = 64;
/// How far daylight is followed into caves, doorways and under trees.
const REACH: u8 = 12;

pub struct Mesh {
    buf: Vec<u8>,
    quads: u32,
}

impl Mesh {
    fn new(ox: i32, oz: i32, scale: u32) -> Self {
        let mut buf = b"ZMF1\0\0\0\0".to_vec();
        buf.extend(ox.to_le_bytes());
        buf.extend(oz.to_le_bytes());
        buf.extend(scale.to_le_bytes());
        Self { buf, quads: 0 }
    }
    fn quad(&mut self, v: [[i32; 3]; 4], c: Rgb, shade: f32) {
        let c = c.map(|c| (c as f32 * shade) as u8);
        for [x, y, z] in v {
            self.buf.extend([x as u8, z as u8]);
            self.buf.extend((y as i16).to_le_bytes());
            self.buf.extend([c[0], c[1], c[2], 255]);
        }
        self.quads += 1;
    }
    /// Axis-aligned face. `lo`/`hi` are corners in the face plane.
    fn face(&mut self, dir: usize, lo: [i32; 3], hi: [i32; 3], c: Rgb) {
        let ([a, b, d], [e, f, g]) = (lo, hi);
        let (v, shade) = match dir {
            0 => ([[a, f, d], [a, f, g], [e, f, g], [e, f, d]], 1.0),  // up
            1 => ([[a, b, d], [e, b, d], [e, b, g], [a, b, g]], 0.5),  // down
            2 => ([[e, b, d], [e, f, d], [e, f, g], [e, b, g]], 0.68), // +x
            3 => ([[a, b, d], [a, b, g], [a, f, g], [a, f, d]], 0.68), // -x
            4 => ([[a, b, g], [e, b, g], [e, f, g], [a, f, g]], 0.82), // +z
            _ => ([[a, b, d], [a, f, d], [e, f, d], [e, b, d]], 0.82), // -z
        };
        self.quad(v, c, shade);
    }
    fn finish(mut self) -> Vec<u8> {
        self.buf[4..8].copy_from_slice(&self.quads.to_le_bytes());
        self.buf
    }
}

/// Full-detail mesh of a 64×64 block tile: every block face reachable by daylight.
/// `get` returns the chunk at absolute chunk coordinates.
pub fn voxels(tx: i32, tz: i32, ceiling: bool, reg: &Registry, get: &mut dyn FnMut(i32, i32) -> Option<Chunk>) -> Option<Vec<u8>> {
    let _ = reg;
    let (ox, oz) = (tx * TILE as i32, tz * TILE as i32);
    const W: usize = TILE + 2;
    let mut chunks = HashMap::new();
    for cz in (oz - 1) >> 4..=(oz + TILE as i32) >> 4 {
        for cx in (ox - 1) >> 4..=(ox + TILE as i32) >> 4 {
            if let Some(c) = get(cx, cz) {
                chunks.insert((cx, cz), c);
            }
        }
    }
    let inside = |c: &(i32, i32)| c.0 * 16 >= ox && c.0 * 16 < ox + TILE as i32 && c.1 * 16 >= oz && c.1 * 16 < oz + TILE as i32;
    if !chunks.keys().any(inside) {
        return None;
    }
    let ymin = chunks.values().map(|c| c.min_y()).min()?;
    let mut ymax = chunks.values().map(|c| c.max_y()).max()?;
    if ceiling {
        // Cut the Nether open below its bedrock roof.
        ymax = ymax.min(100);
    }
    let solid = |b: &crate::blocks::Block| matches!(b.kind, Kind::Solid | Kind::Water);
    // Surface heights bound the volume so deep stone is never touched.
    let mut top = vec![i32::MIN; W * W];
    for z in 0..W {
        for x in 0..W {
            let (wx, wz) = (ox + x as i32 - 1, oz + z as i32 - 1);
            let Some(c) = chunks.get(&(wx >> 4, wz >> 4)) else { continue };
            top[z * W + x] = (c.min_y()..=c.max_y().min(ymax)).rev().find(|y| c.block((wx & 15) as usize, *y, (wz & 15) as usize).is_some_and(|b| solid(b))).unwrap_or(i32::MIN);
        }
    }
    let hi = top.iter().max().copied().filter(|t| *t > i32::MIN)? + 2;
    let lo = (top.iter().filter(|t| **t > i32::MIN).min()? - REACH as i32).max(ymin);
    let h = (hi - lo) as usize;
    let at = |x: usize, y: usize, z: usize| (y * W + z) * W + x;

    // 0 = open, 1 = outside the generated world, n = colours[n-2]
    let mut cells = vec![0u16; W * W * h];
    let mut colours: Vec<Rgb> = vec![];
    let mut index: HashMap<Rgb, u16> = HashMap::new();
    for z in 0..W {
        for x in 0..W {
            let (wx, wz) = (ox + x as i32 - 1, oz + z as i32 - 1);
            let Some(c) = chunks.get(&(wx >> 4, wz >> 4)) else {
                (0..h).for_each(|y| cells[at(x, y, z)] = 1);
                continue;
            };
            let (lx, lz) = ((wx & 15) as usize, (wz & 15) as usize);
            for y in 0..h {
                let wy = lo + y as i32;
                if wy > ymax {
                    break;
                }
                let Some(b) = c.block(lx, wy, lz).filter(|b| solid(b)) else { continue };
                let rgb = if b.kind == Kind::Water {
                    let floor = (1..24).find(|d| c.block(lx, wy - d, lz).is_none_or(|b| b.kind == Kind::Solid)).unwrap_or(24);
                    // Quantised so that neighbouring faces still merge.
                    underwater([110, 110, 90], floor / 3 * 3)
                } else {
                    c.color(b, lx, wy, lz)
                };
                cells[at(x, y, z)] = *index.entry(rgb).or_insert_with(|| {
                    colours.push(rgb);
                    colours.len() as u16 + 1
                });
            }
        }
    }

    // Daylight: open columns first, then a bounded flood fill.
    let mut lit = vec![0u8; cells.len()];
    let mut queue = std::collections::VecDeque::new();
    for z in 0..W {
        for x in 0..W {
            for y in (0..h).rev() {
                let i = at(x, y, z);
                if cells[i] != 0 {
                    break;
                }
                lit[i] = REACH;
                queue.push_back((x, y, z));
            }
        }
    }
    while let Some((x, y, z)) = queue.pop_front() {
        let l = lit[at(x, y, z)];
        if l <= 1 {
            continue;
        }
        let mut go = |x: usize, y: usize, z: usize| {
            let i = at(x, y, z);
            if cells[i] == 0 && lit[i] == 0 {
                lit[i] = l - 1;
                queue.push_back((x, y, z));
            }
        };
        if x > 0 { go(x - 1, y, z) }
        if x + 1 < W { go(x + 1, y, z) }
        if z > 0 { go(x, y, z - 1) }
        if z + 1 < W { go(x, y, z + 1) }
        if y > 0 { go(x, y - 1, z) }
        if y + 1 < h { go(x, y + 1, z) }
    }

    let mut mesh = Mesh::new(ox, oz, 1);
    // Greedy meshing. Axes: (layer, u, v) per direction pair.
    let dims = [h, W, W]; // y, x, z
    for dir in 0..6 {
        let (axis, positive) = (dir / 2, dir % 2 == 0);
        let (ua, va) = [(1, 2), (0, 2), (0, 1)][axis];
        // The one-block border only hides faces; it is not drawn.
        let range = |a: usize| if a == 0 { 0..h } else { 1..W - 1 };
        for layer in range(axis) {
            let next = if positive { layer + 1 } else { layer.wrapping_sub(1) };
            if next >= dims[axis] {
                continue;
            }
            let (nu, nv) = (dims[ua], dims[va]);
            let mut mask = vec![0u16; nu * nv];
            for u in range(ua) {
                for v in range(va) {
                    let mut p = [0; 3];
                    (p[axis], p[ua], p[va]) = (layer, u, v);
                    let c = cells[at(p[1], p[0], p[2])];
                    if c < 2 {
                        continue;
                    }
                    p[axis] = next;
                    let n = at(p[1], p[0], p[2]);
                    if cells[n] == 0 && lit[n] > 0 {
                        mask[u * nv + v] = c;
                    }
                }
            }
            for u in 0..nu {
                let mut v = 0;
                while v < nv {
                    let c = mask[u * nv + v];
                    if c == 0 {
                        v += 1;
                        continue;
                    }
                    let mut dv = 1;
                    while v + dv < nv && mask[u * nv + v + dv] == c {
                        dv += 1;
                    }
                    let mut du = 1;
                    while u + du < nu && (v..v + dv).all(|k| mask[(u + du) * nv + k] == c) {
                        du += 1;
                    }
                    for a in u..u + du {
                        mask[a * nv + v..a * nv + v + dv].fill(0);
                    }
                    let (mut a, mut b) = ([0i32; 3], [0i32; 3]);
                    (a[axis], a[ua], a[va]) = (layer as i32, u as i32, v as i32);
                    (b[axis], b[ua], b[va]) = (layer as i32 + 1, (u + du) as i32, (v + dv) as i32);
                    // [y, x, z] with border → tile-local [x, y, z]
                    let conv = |p: [i32; 3]| [p[1] - 1, p[0] + lo, p[2] - 1];
                    mesh.face([0, 1, 2, 3, 4, 5][dir], conv(a), conv(b), colours[c as usize - 2]);
                    v += dv;
                }
            }
        }
    }
    Some(mesh.finish())
}

/// Coarse terrain for distant tiles: one column per `scale` blocks, from the surface cache.
/// `sample(x, z)` returns height and colour at world coordinates.
pub fn heightfield(tx: i32, tz: i32, lod: u32, sample: &mut dyn FnMut(i32, i32) -> Option<(i16, Rgb)>) -> Option<Vec<u8>> {
    let scale = 1i32 << lod;
    let span = TILE as i32 * scale;
    let (ox, oz) = (tx * span, tz * span);
    const W: usize = TILE + 2;
    let mut cells: Vec<Option<(i32, Rgb)>> = vec![None; W * W];
    for z in 0..W {
        for x in 0..W {
            let (wx, wz) = (ox + (x as i32 - 1) * scale + scale / 2, oz + (z as i32 - 1) * scale + scale / 2);
            cells[z * W + x] = sample(wx, wz).filter(|s| s.0 != EMPTY).map(|s| (s.0 as i32 + 1, s.1));
        }
    }
    let mut m = Mesh::new(ox, oz, scale as u32);
    for z in 0..TILE {
        let mut x = 0;
        while x < TILE {
            let i = (z + 1) * W + x + 1;
            let Some((h, c)) = cells[i] else {
                x += 1;
                continue;
            };
            let mut n = 1;
            while x + n < TILE && cells[i + n] == Some((h, c)) {
                n += 1;
            }
            let (xi, zi) = (x as i32, z as i32);
            m.face(0, [xi, h, zi], [xi + n as i32, h, zi + 1], c);
            for k in 0..n {
                let (j, xk) = (i + k, xi + k as i32);
                for (dir, o) in [(2, j + 1), (3, j - 1), (4, j + W), (5, j - W)] {
                    // At the edge of the explored world, draw a short skirt instead of a wall to bedrock.
                    let low = cells[o].map_or(h - 8, |n| n.0);
                    if low < h {
                        m.face(dir, [xk, low, zi], [xk + 1, h, zi + 1], c);
                    }
                }
            }
            x += n;
        }
    }
    (m.quads > 0).then(|| m.finish())
}
