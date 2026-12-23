//! Renders worlds written here in the real on-disk formats of three Minecraft eras.
use super::*;
use crate::blocks::Rgb;
use std::io::Write;

fn c(v: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}
fn name(n: &str) -> Nbt {
    c(vec![("Name", Nbt::Str(format!("minecraft:{n}")))])
}

/// Ground at y=0..=3 (grass on top), one `extra` block at local (5, 4, 6).
fn modern(extra: &str) -> Nbt {
    let mut longs = vec![0i64; 256];
    let mut set = |x: usize, y: usize, z: usize, v: i64| {
        let i = y * 256 + z * 16 + x;
        longs[i / 16] |= v << (i % 16 * 4);
    };
    for y in 0..4 {
        (0..256).for_each(|i| set(i % 16, y, i / 16, if y == 3 { 2 } else { 1 }));
    }
    set(5, 4, 6, 3);
    let sec = c(vec![
        ("Y", Nbt::Byte(0)),
        ("block_states", c(vec![("palette", Nbt::List(vec![name("air"), name("stone"), name("grass_block"), name(extra)])), ("data", Nbt::Longs(longs))])),
        ("biomes", c(vec![("palette", Nbt::List(vec![Nbt::Str("minecraft:plains".into())]))])),
    ]);
    c(vec![("DataVersion", Nbt::Int(3955)), ("Status", Nbt::Str("minecraft:full".into())), ("sections", Nbt::List(vec![sec]))])
}

/// The 26.x layout: text palettes, lower-case status and one biome per block.
#[test]
fn reads_text_palettes_and_block_biomes() {
    let mut longs = vec![0i64; 256];
    longs[..16].fill(0x1111_1111_1111_1111);
    let mut bio = vec![0i64; 64];
    bio[..2].fill(-1); // z = 0..8 of y = 0 is desert
    let s = |v: &str| Nbt::Str(v.into());
    let sec = c(vec![
        ("Y", Nbt::Byte(0)),
        ("block_states", c(vec![("palette", Nbt::List(vec![s("minecraft:air"), s("minecraft:grass_block[snowy=false]")])), ("data", Nbt::Longs(longs))])),
        ("biomes", c(vec![("palette", Nbt::List(vec![s("minecraft:swamp"), s("minecraft:desert")])), ("data", Nbt::Longs(bio))])),
    ]);
    let n = c(vec![("DataVersion", Nbt::Int(5141)), ("status", s("minecraft:full")), ("sections", Nbt::List(vec![sec.clone()]))]);
    let ch = chunk::Chunk::parse(&nbt::write::to_bytes(&n), &Default::default()).unwrap().unwrap();
    let b = ch.block(3, 0, 3).unwrap();
    assert!(b.kind == blocks::Kind::Solid && b.tint == blocks::Tint::Grass);
    assert!(ch.block(3, 1, 3).is_none_or(|b| b.kind == blocks::Kind::Air));
    assert_ne!(ch.color(b, 3, 0, 3), ch.color(b, 3, 0, 12));
    let n = c(vec![("status", s("minecraft:structure_starts")), ("sections", Nbt::List(vec![sec]))]);
    assert!(chunk::Chunk::parse(&nbt::write::to_bytes(&n), &Default::default()).unwrap().is_none());
}

fn legacy() -> Nbt {
    let mut b = vec![0u8; 4096];
    b[..256].fill(35);
    let mut d = vec![0u8; 2048];
    d[..128].fill(0xEE); // red wool
    c(vec![("DataVersion", Nbt::Int(1343)), ("Level", c(vec![("Sections", Nbt::List(vec![c(vec![("Y", Nbt::Byte(0)), ("Blocks", Nbt::Bytes(b)), ("Data", Nbt::Bytes(d))])]))]))])
}

fn write_region(dir: &Path, rx: i32, rz: i32, chunks: &[(usize, &Nbt, u32, u8)]) {
    std::fs::create_dir_all(dir).unwrap();
    let mut f = vec![0u8; 8192];
    for (i, n, stamp, comp) in chunks {
        let raw = nbt::write::to_bytes(n);
        let body = match comp {
            2 => {
                let mut z = flate2::write::ZlibEncoder::new(vec![], Default::default());
                z.write_all(&raw).unwrap();
                z.finish().unwrap()
            }
            4 => {
                let z = lz4_flex::block::compress(&raw);
                let mut o = b"LZ4Block\x26".to_vec();
                o.extend((z.len() as u32).to_le_bytes());
                o.extend((raw.len() as u32).to_le_bytes());
                o.extend([0; 4]);
                o.extend(z);
                o
            }
            _ => raw,
        };
        let sector = f.len() / 4096;
        f.extend((body.len() as u32 + 1).to_be_bytes());
        f.push(*comp);
        f.extend(body);
        f.resize(f.len().div_ceil(4096) * 4096, 0);
        let count = f.len() / 4096 - sector;
        f[i * 4..i * 4 + 4].copy_from_slice(&(((sector << 8) | count) as u32).to_be_bytes());
        f[4096 + i * 4..4100 + i * 4].copy_from_slice(&stamp.to_be_bytes());
    }
    std::fs::write(dir.join(format!("r.{rx}.{rz}.mca")), f).unwrap();
}

fn pixel(w: &World, dim: &str, x: usize, z: usize) -> [u8; 4] {
    let (_, _, p) = render::decode_png(&w.tile(dim, 0, 0, 0).unwrap().unwrap()).unwrap();
    p[(z * 512 + x) * 4..][..4].try_into().unwrap()
}

fn drain(w: &World) -> usize {
    w.scan();
    std::iter::from_fn(|| w.render_next()).map(|r| r.unwrap().chunks).sum()
}

fn near(a: [u8; 4], b: Rgb) -> bool {
    (0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() < 60)
}

#[test]
fn renders_and_updates_incrementally() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("world/region");
    let a = modern("red_wool");
    write_region(&r, 0, 0, &[(0, &a, 100, 2), (33, &a, 100, 4), (2, &a, 100, 3)]);
    let before = std::fs::read(r.join("r.0.0.mca")).unwrap();
    let w = World::new(t.path().into(), "world", t.path().join("cache"));
    assert_eq!(drain(&w), 3);
    assert_eq!(before, std::fs::read(r.join("r.0.0.mca")).unwrap(), "world must not be modified");
    assert!(near(pixel(&w, "overworld", 5, 6), [0x8e, 0x20, 0x20]));
    assert!(near(pixel(&w, "overworld", 16 + 5, 16 + 6), [0x8e, 0x20, 0x20]), "lz4 chunk");
    let g = pixel(&w, "overworld", 1, 1);
    assert!(g[1] > g[0] && g[1] > g[2], "tinted grass, got {g:?}");
    assert_eq!(pixel(&w, "overworld", 20, 1)[3], 0, "ungenerated chunk stays transparent");
    assert_eq!(drain(&w), 0, "nothing changed");

    let b = modern("diamond_block");
    write_region(&r, 0, 0, &[(0, &b, 101, 2), (33, &a, 100, 4), (2, &a, 100, 3)]);
    assert_eq!(drain(&w), 1, "only the modified chunk is redrawn");
    assert!(near(pixel(&w, "overworld", 5, 6), [0x62, 0xed, 0xe4]));
    // Zoomed tile is rebuilt too.
    assert!(w.tile("overworld", 1, 0, 0).unwrap().is_some());
    assert!(w.tile("overworld", 1, 5, 5).unwrap().is_none());
}

#[test]
fn corrupt_chunk_keeps_previous_pixels() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("world/region");
    write_region(&r, 0, 0, &[(0, &modern("red_wool"), 100, 2)]);
    let w = World::new(t.path().into(), "world", t.path().join("cache"));
    drain(&w);
    let old = pixel(&w, "overworld", 5, 6);
    let mut f = std::fs::read(r.join("r.0.0.mca")).unwrap();
    f[4099] = 200;
    f[8200..8260].fill(0xAA);
    f.extend([0; 4096]);
    std::fs::write(r.join("r.0.0.mca"), f).unwrap();
    assert_eq!(drain(&w), 0);
    assert_eq!(pixel(&w, "overworld", 5, 6), old);
}

#[test]
fn legacy_numeric_ids() {
    let t = tempfile::tempdir().unwrap();
    write_region(&t.path().join("world/region"), 0, 0, &[(0, &legacy(), 1, 2)]);
    let w = World::new(t.path().into(), "world", t.path().join("cache"));
    assert_eq!(drain(&w), 1);
    assert!(near(pixel(&w, "overworld", 3, 3), [0x8e, 0x20, 0x20]));
}

#[test]
fn dimension_layouts() {
    let t = tempfile::tempdir().unwrap();
    let n = modern("stone");
    for d in ["world/region", "world/DIM-1/region", "world_the_end/DIM1/region", "world/dimensions/mymod/deep/cave/region", "old/region"] {
        write_region(&t.path().join(d), 0, 0, &[(0, &n, 1, 2)]);
    }
    std::fs::write(t.path().join("old/level.dat"), b"x").unwrap();
    let w = World::new(t.path().into(), "world", t.path().join("cache"));
    let ids: Vec<_> = w.dimensions().iter().map(|d| (d.key.clone(), d.id.clone())).collect();
    let want = [("overworld", "minecraft:overworld"), ("the_nether", "minecraft:the_nether"), ("the_end", "minecraft:the_end"), ("mymod-deep-cave", "mymod:deep/cave"), ("old--overworld", "minecraft:overworld")];
    assert_eq!(ids, want.map(|(a, b)| (a.to_string(), b.to_string())));
    // 26.x layout: everything under dimensions/minecraft.
    let t = tempfile::tempdir().unwrap();
    for d in ["overworld", "the_nether"] {
        write_region(&t.path().join("world/dimensions/minecraft").join(d).join("region"), 0, 0, &[(0, &n, 1, 2)]);
    }
    let w = World::new(t.path().into(), "world", t.path().join("cache"));
    assert_eq!(w.dimensions().iter().map(|d| d.key.as_str()).collect::<Vec<_>>(), ["overworld", "the_nether"]);
}

type V = [i32; 3];
fn quads(m: &[u8]) -> Vec<[V; 4]> {
    assert_eq!(&m[..4], b"ZMF1");
    let n = u32::from_le_bytes(m[4..8].try_into().unwrap()) as usize;
    assert_eq!(m.len(), 20 + n * 32);
    m[20..].chunks_exact(32).map(|q| std::array::from_fn(|i| { let v = &q[i * 8..]; [v[0] as i32, i16::from_le_bytes([v[2], v[3]]) as i32, v[1] as i32] })).collect()
}
fn normal(q: &[V; 4]) -> V {
    let s = |a: V, b: V| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let (a, b) = (s(q[1], q[0]), s(q[2], q[0]));
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]].map(i32::signum)
}

#[test]
fn meshes() {
    let t = tempfile::tempdir().unwrap();
    write_region(&t.path().join("world/region"), 0, 0, &[(0, &modern("red_wool"), 1, 2)]);
    let w = World::new(t.path().into(), "world", t.path().join("cache"));
    drain(&w);
    let q = quads(&w.mesh("overworld", 0, 0, 0).unwrap().unwrap());
    // The wool cube shows its top and four sides, each facing outward.
    let cube: Vec<_> = q.iter().filter(|q| q.iter().all(|v| (5..=6).contains(&v[0]) && (4..=5).contains(&v[1]) && (6..=7).contains(&v[2]))).collect();
    let mut n: Vec<V> = cube.iter().map(|q| normal(q)).collect();
    n.sort();
    assert_eq!(n, [[-1, 0, 0], [0, 0, -1], [0, 0, 1], [0, 1, 0], [1, 0, 0]]);
    // Outward: the +x face lies on the +x side of the cube.
    assert!(cube.iter().any(|q| normal(q) == [1, 0, 0] && q[0][0] == 6));
    // Grass top is greedily merged: 255 cells in a handful of quads.
    let tops = q.iter().filter(|q| normal(q) == [0, 1, 0] && q[0][1] == 4).count();
    assert!(tops <= 4, "{tops}");
    assert!(w.mesh("overworld", 0, 3, 3).unwrap().is_none());
    let far = quads(&w.mesh("overworld", 1, 0, 0).unwrap().unwrap());
    assert!(far.iter().any(|q| normal(q) == [0, 1, 0]) && far.iter().all(|q| normal(q) != [0, -1, 0]));
}

#[test]
fn globe_projection_is_centred() {
    let t = tempfile::tempdir().unwrap();
    write_region(&t.path().join("world/region"), 0, 0, &[(0, &modern("stone"), 1, 2)]);
    let w = World::new(t.path().into(), "world", t.path().join("cache"));
    assert!(w.globe("overworld", 512).is_err(), "nothing rendered yet");
    drain(&w);
    let g = w.globe_info("overworld").unwrap();
    assert_eq!((g.center_x, g.center_z), (256.0, 256.0));
    let (gw, gh, p) = render::decode_png(&w.globe("overworld", 512).unwrap()).unwrap();
    assert_eq!((gw, gh), (512, 256));
    let px = |x: f64, z: f64| {
        let u = ((x - g.center_x) / g.blocks_per_degree / 360.0 + 0.5) * gw as f64;
        let v = ((z - g.center_z) / g.blocks_per_degree / 180.0 + 0.5) * gh as f64;
        let i = (v as usize * gw + u as usize) * 4;
        [p[i], p[i + 1], p[i + 2]]
    };
    assert_ne!(px(8.0, 8.0), [13, 17, 33]);
    assert_eq!(px(300.0, 300.0), [13, 17, 33]);
}
