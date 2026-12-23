//! ZMF WorldVision V1 — renders maps from a Minecraft world folder, strictly read-only.
//!
//! Runs outside the Minecraft process and needs no mod, plugin or datapack: it reads the
//! region files the server has saved.
pub mod blocks;
pub mod chunk;
pub mod mesh;
pub mod nbt;
pub mod region;
pub mod render;

use anyhow::{Context, Result};
use blocks::Registry;
use nbt::Nbt;
use render::{Surface, EMPTY, SIZE};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_ZOOM: u32 = 6;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Dimension {
    /// URL-safe identifier.
    pub key: String,
    /// Minecraft id such as `minecraft:the_nether`, matching player data.
    pub id: String,
    pub name: String,
    pub world: String,
    #[serde(skip)]
    pub region_dir: PathBuf,
    #[serde(skip)]
    pub ceiling: bool,
}

#[derive(Clone, Copy, Default)]
struct RegionState {
    /// Modification time and length already rendered.
    seen: (u64, u64),
    rendered_ms: i64,
    chunks: u32,
}

#[derive(Default)]
struct DimState {
    regions: BTreeMap<(i32, i32), RegionState>,
    /// Files changed on disk but not rendered yet.
    pending: Vec<(i32, i32)>,
}

#[derive(Serialize)]
pub struct DimInfo {
    #[serde(flatten)]
    pub dim: Dimension,
    pub regions: usize,
    pub pending: usize,
    pub chunks: u32,
    /// Inclusive block bounds [min_x, min_z, max_x, max_z] of rendered regions.
    pub bounds: Option<[i32; 4]>,
    pub last_render: Option<i64>,
}

#[derive(Serialize, Default, Clone)]
pub struct WorldMeta {
    pub spawn: Option<[i32; 3]>,
    pub border_center: Option<[f64; 2]>,
    pub border_size: Option<f64>,
    pub version: Option<String>,
    pub data_version: Option<i64>,
    pub level_name: Option<String>,
}

#[derive(Serialize)]
pub struct GlobeInfo {
    pub center_x: f64,
    pub center_z: f64,
    pub blocks_per_degree: f64,
}

#[derive(Serialize, Clone)]
pub struct TileChange {
    pub dim: String,
    pub x: i32,
    pub z: i32,
    pub chunks: usize,
}

type SurfaceCache = Mutex<Vec<((String, i32, i32), Arc<Surface>)>>;

pub struct World {
    server_dir: PathBuf,
    level: RwLock<String>,
    cache: PathBuf,
    pub registry: Registry,
    dims: RwLock<Vec<Dimension>>,
    state: Mutex<HashMap<String, DimState>>,
    recent: SurfaceCache,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn file_sig(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos() as u64, m.len()))
}

impl World {
    pub fn new(server_dir: PathBuf, level: &str, cache: PathBuf) -> Self {
        let w = Self { server_dir, level: RwLock::new(level.into()), cache, registry: Registry::default(), dims: Default::default(), state: Default::default(), recent: Default::default() };
        w.discover();
        w
    }

    pub fn set_level(&self, level: &str) {
        if *self.level.read().unwrap() != level {
            *self.level.write().unwrap() = level.into();
            self.reset();
        }
    }

    /// Forget everything rendered, e.g. after a restore or world import.
    pub fn reset(&self) {
        self.state.lock().unwrap().clear();
        self.recent.lock().unwrap().clear();
        std::fs::remove_dir_all(&self.cache).ok();
        self.discover();
    }

    pub fn dimensions(&self) -> Vec<Dimension> {
        self.dims.read().unwrap().clone()
    }

    fn dim(&self, key: &str) -> Result<Dimension> {
        self.dims.read().unwrap().iter().find(|d| d.key == key).cloned().context("unknown dimension")
    }

    /// Find dimension folders in every world layout: Vanilla `DIM-1`, Paper's separate world
    /// folders, `dimensions/<namespace>/<path>` and the 26.x layout, and extra imported worlds.
    pub fn discover(&self) {
        let level = self.level.read().unwrap().clone();
        let mut out: Vec<Dimension> = vec![];
        let mut roots: Vec<String> = std::fs::read_dir(&self.server_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| *n == level || n.starts_with(&format!("{level}_")) || self.server_dir.join(n).join("level.dat").exists())
            .collect();
        roots.sort_by_key(|n| (*n != level, !n.starts_with(&level), n.clone()));
        for root in roots {
            let main = root == level;
            let split = root == format!("{level}_nether") || root == format!("{level}_the_end");
            let mut found = vec![];
            find_regions(&self.server_dir.join(&root), String::new(), 0, &mut found);
            for (rel, dir) in found {
                let id = dimension_id(&rel);
                if out.iter().any(|d| d.id == id && d.region_dir == dir) {
                    continue;
                }
                let own_world = !main && !split;
                let mut name = id.strip_prefix("minecraft:").unwrap_or(&id).replace('_', " ");
                if own_world {
                    name = format!("{root}: {name}");
                }
                let slug = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' }).collect::<String>();
                let mut key = slug(id.strip_prefix("minecraft:").unwrap_or(&id));
                if own_world {
                    key = format!("{}--{key}", slug(&root));
                }
                while out.iter().any(|d| d.key == key) {
                    key.push('-');
                }
                out.push(Dimension { ceiling: id == "minecraft:the_nether", key, id, name, world: root.clone(), region_dir: dir });
            }
        }
        let rank = |d: &Dimension| (d.world != level && !d.world.starts_with(&format!("{level}_")), ["minecraft:overworld", "minecraft:the_nether", "minecraft:the_end"].iter().position(|i| *i == d.id).unwrap_or(9));
        out.sort_by_key(rank);
        *self.dims.write().unwrap() = out;
    }

    pub fn world_dir(&self) -> PathBuf {
        self.server_dir.join(&*self.level.read().unwrap())
    }

    pub fn meta(&self) -> WorldMeta {
        let dir = self.world_dir();
        let Ok(l) = nbt::read_file(&dir.join("level.dat")) else { return Default::default() };
        let d = l.get("Data").unwrap_or(&l);
        let int = |k: &str| d.get(k).and_then(Nbt::i64).map(|v| v as i32);
        let mut m = WorldMeta {
            spawn: match (int("SpawnX"), int("SpawnY"), int("SpawnZ")) {
                (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                _ => match d.path("spawn.pos") {
                    Some(Nbt::Ints(p)) if p.len() == 3 => Some([p[0], p[1], p[2]]),
                    _ => None,
                },
            },
            version: d.path("Version.Name").and_then(Nbt::str).map(String::from),
            data_version: d.get("DataVersion").and_then(Nbt::i64),
            level_name: d.get("LevelName").and_then(Nbt::str).map(String::from),
            ..Default::default()
        };
        let mut border = |n: &Nbt, x: &str, z: &str, s: &str| {
            if let (Some(x), Some(z), Some(s)) = (n.get(x).and_then(Nbt::f64), n.get(z).and_then(Nbt::f64), n.get(s).and_then(Nbt::f64)) {
                (m.border_center, m.border_size) = (Some([x, z]), Some(s));
            }
        };
        border(d, "BorderCenterX", "BorderCenterZ", "BorderSize");
        // Newer releases moved the border out of level.dat.
        for p in ["data/world_border.dat", "data/minecraft/world_border.dat", "dimensions/minecraft/overworld/data/minecraft/world_border.dat", "dimensions/minecraft/overworld/data/world_border.dat"] {
            if let Ok(n) = nbt::read_file(&dir.join(p)) {
                border(n.get("data").unwrap_or(&n), "center_x", "center_z", "size");
            }
        }
        m
    }

    fn surface_path(&self, dim: &str, x: i32, z: i32) -> PathBuf {
        self.cache.join(dim).join(format!("{x}.{z}.zrc"))
    }
    fn tile_path(&self, dim: &str, zoom: u32, x: i32, z: i32) -> PathBuf {
        self.cache.join(dim).join(format!("z{zoom}")).join(format!("{x}.{z}.png"))
    }

    /// Compare region files with what was rendered. Returns the number of regions waiting.
    pub fn scan(&self) -> usize {
        self.discover();
        let dims = self.dimensions();
        let mut st = self.state.lock().unwrap();
        st.retain(|k, _| dims.iter().any(|d| d.key == *k));
        let mut waiting = 0;
        for d in &dims {
            let s = st.entry(d.key.clone()).or_default();
            let mut present = vec![];
            for e in std::fs::read_dir(&d.region_dir).into_iter().flatten().flatten() {
                let Some(pos) = region_pos(&e.file_name().to_string_lossy()) else { continue };
                present.push(pos);
                let Some(sig) = file_sig(&e.path()) else { continue };
                if s.regions.get(&pos).map(|r| r.seen) != Some(sig) && !s.pending.contains(&pos) {
                    s.pending.push(pos);
                }
            }
            s.regions.retain(|k, _| present.contains(k));
            s.pending.retain(|k| present.contains(k));
            // Nearest to the origin last, because rendering pops from the end.
            s.pending.sort_by_key(|(x, z)| std::cmp::Reverse(x.abs().max(z.abs())));
            waiting += s.pending.len();
        }
        waiting
    }

    /// Render one waiting region. `None` when there is nothing to do.
    pub fn render_next(&self) -> Option<Result<TileChange>> {
        let (key, pos) = {
            let mut st = self.state.lock().unwrap();
            let k = self.dimensions().into_iter().find(|d| st.get(&d.key).is_some_and(|s| !s.pending.is_empty()))?.key;
            let p = st.get_mut(&k)?.pending.pop()?;
            (k, p)
        };
        Some(self.render_region(&key, pos))
    }

    fn render_region(&self, key: &str, (x, z): (i32, i32)) -> Result<TileChange> {
        let d = self.dim(key)?;
        // Taken before reading, so a write during rendering triggers another pass.
        let sig = file_sig(&d.region_dir.join(format!("r.{x}.{z}.mca"))).context("region disappeared")?;
        let path = self.surface_path(key, x, z);
        let mut s = Surface::load(&path).unwrap_or_default();
        let chunks = s.update(&d.region_dir, x, z, &self.registry, d.ceiling)?;
        if chunks > 0 || !path.exists() {
            s.save(&path)?;
            render::write_atomic(&self.tile_path(key, 0, x, z), &render::encode_png(SIZE, SIZE, &s.image())?)?;
            for zoom in 1..=MAX_ZOOM {
                std::fs::remove_file(self.tile_path(key, zoom, x >> zoom, z >> zoom)).ok();
            }
            self.recent.lock().unwrap().retain(|e| e.0 != (key.to_string(), x, z));
        }
        let drawn = s.stamps.iter().enumerate().filter(|(i, st)| **st != 0 && s.height[(i / 32 * 16 + 8) * SIZE + i % 32 * 16 + 8] != EMPTY).count() as u32;
        self.state.lock().unwrap().entry(key.into()).or_default().regions.insert((x, z), RegionState { seen: sig, rendered_ms: now_ms(), chunks: drawn });
        Ok(TileChange { dim: key.into(), x, z, chunks })
    }

    pub fn info(&self) -> Vec<DimInfo> {
        let st = self.state.lock().unwrap();
        self.dimensions()
            .into_iter()
            .map(|dim| {
                let s = st.get(&dim.key);
                let r: Vec<_> = s.map(|s| s.regions.iter().filter(|r| r.1.chunks > 0).collect()).unwrap_or_default();
                let bounds = (!r.is_empty()).then(|| {
                    let (x, z) = (r.iter().map(|r| r.0 .0), r.iter().map(|r| r.0 .1));
                    [x.clone().min().unwrap() * 512, z.clone().min().unwrap() * 512, x.max().unwrap() * 512 + 511, z.max().unwrap() * 512 + 511]
                });
                DimInfo { regions: r.len(), pending: s.map_or(0, |s| s.pending.len()), chunks: r.iter().map(|r| r.1.chunks).sum(), bounds, last_render: r.iter().map(|r| r.1.rendered_ms).max(), dim }
            })
            .collect()
    }

    /// PNG tile covering 512·2^zoom blocks, or None where nothing was generated.
    pub fn tile(&self, key: &str, zoom: u32, x: i32, z: i32) -> Result<Option<Vec<u8>>> {
        self.dim(key)?;
        if zoom > MAX_ZOOM {
            anyhow::bail!("zoom out of range");
        }
        let p = self.tile_path(key, zoom, x, z);
        if let Ok(b) = std::fs::read(&p) {
            return Ok(Some(b));
        }
        if zoom == 0 {
            return Ok(None);
        }
        let any = self.state.lock().unwrap().get(key).is_some_and(|s| s.regions.keys().any(|r| (r.0 >> zoom, r.1 >> zoom) == (x, z)));
        if !any {
            return Ok(None);
        }
        let mut out = vec![0u8; SIZE * SIZE * 4];
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let Some(b) = self.tile(key, zoom - 1, x * 2 + dx, z * 2 + dz)? else { continue };
            let (_, _, src) = render::decode_png(&b)?;
            for v in 0..SIZE / 2 {
                for u in 0..SIZE / 2 {
                    let mut acc = [0u32; 4];
                    for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let q = ((v * 2 + b) * SIZE + u * 2 + a) * 4;
                        if src[q + 3] > 0 {
                            (0..3).for_each(|c| acc[c] += src[q + c] as u32);
                            acc[3] += 1;
                        }
                    }
                    if acc[3] > 0 {
                        let o = ((v + dz as usize * SIZE / 2) * SIZE + u + dx as usize * SIZE / 2) * 4;
                        (0..3).for_each(|c| out[o + c] = (acc[c] / acc[3]) as u8);
                        out[o + 3] = 255;
                    }
                }
            }
        }
        let png = render::encode_png(SIZE, SIZE, &out)?;
        render::write_atomic(&p, &png)?;
        Ok(Some(png))
    }

    fn surface(&self, key: &str, x: i32, z: i32) -> Option<Arc<Surface>> {
        let id = (key.to_string(), x, z);
        let mut c = self.recent.lock().unwrap();
        if let Some(i) = c.iter().position(|e| e.0 == id) {
            let e = c.remove(i);
            c.push(e.clone());
            return Some(e.1);
        }
        let s = Arc::new(Surface::load(&self.surface_path(key, x, z)).ok()?);
        // ~1.3 MB each.
        if c.len() >= 24 {
            c.remove(0);
        }
        c.push((id, s.clone()));
        Some(s)
    }

    /// Mesh of a 64-cell tile. LOD 0 is block-accurate; LOD n uses 2^n-block columns.
    pub fn mesh(&self, key: &str, lod: u32, tx: i32, tz: i32) -> Result<Option<Vec<u8>>> {
        let d = self.dim(key)?;
        const LIMIT: i32 = 30_000_000 / 64;
        if lod > 5 || tx.abs() > LIMIT || tz.abs() > LIMIT {
            anyhow::bail!("tile out of range");
        }
        if lod == 0 {
            return Ok(mesh::voxels(tx, tz, d.ceiling, &self.registry, &mut |cx, cz| {
                region::read_chunk(&d.region_dir, cx, cz).ok().flatten().and_then(|r| chunk::Chunk::parse(&r, &self.registry).ok().flatten())
            }));
        }
        let mut held: HashMap<(i32, i32), Option<Arc<Surface>>> = HashMap::new();
        Ok(mesh::heightfield(tx, tz, lod, &mut |x, z| {
            let s = held.entry((x >> 9, z >> 9)).or_insert_with(|| self.surface(key, x >> 9, z >> 9)).as_ref()?;
            let p = (z & 511) as usize * SIZE + (x & 511) as usize;
            Some((s.height[p], s.rgb[p]))
        }))
    }

    /// Surface height at a block column, if rendered.
    pub fn height(&self, key: &str, x: i32, z: i32) -> Option<i16> {
        self.surface(key, x >> 9, z >> 9).map(|s| s.height[(z & 511) as usize * SIZE + (x & 511) as usize]).filter(|h| *h != EMPTY)
    }

    pub fn globe_info(&self, key: &str) -> Result<GlobeInfo> {
        let i = self.info().into_iter().find(|i| i.dim.key == key).context("unknown dimension")?;
        let b = i.bounds.context("nothing explored yet")?;
        // Explored area spans at most ±70° latitude and ±170° longitude, away from the poles.
        let half_z = (b[3] - b[1] + 1) as f64 / 2.0;
        let half_x = (b[2] - b[0] + 1) as f64 / 2.0;
        Ok(GlobeInfo { center_x: (b[0] + b[2] + 1) as f64 / 2.0, center_z: (b[1] + b[3] + 1) as f64 / 2.0, blocks_per_degree: (half_z / 70.0).max(half_x / 170.0) })
    }

    /// Equirectangular projection of the explored world. Unexplored areas are a flat dark colour.
    pub fn globe(&self, key: &str, width: usize) -> Result<Vec<u8>> {
        let g = self.globe_info(key)?;
        let (w, h) = (width.clamp(256, 4096), width.clamp(256, 4096) / 2);
        let per_px = g.blocks_per_degree * 360.0 / w as f64;
        let zoom = (per_px.log2().floor().max(0.0) as u32).min(MAX_ZOOM);
        let mut tiles: HashMap<(i32, i32), Option<Vec<u8>>> = HashMap::new();
        let mut out = Vec::with_capacity(w * h * 4);
        for py in 0..h {
            for px in 0..w {
                let x = (g.center_x + (px as f64 + 0.5 - w as f64 / 2.0) * per_px).floor() as i32 >> zoom;
                let z = (g.center_z + (py as f64 + 0.5 - h as f64 / 2.0) * per_px).floor() as i32 >> zoom;
                let t = tiles.entry((x >> 9, z >> 9)).or_insert_with(|| self.tile(key, zoom, x >> 9, z >> 9).ok().flatten().and_then(|b| render::decode_png(&b).ok()).map(|d| d.2));
                let q = ((z & 511) as usize * SIZE + (x & 511) as usize) * 4;
                match t {
                    Some(t) if t[q + 3] > 0 => out.extend([t[q], t[q + 1], t[q + 2], 255]),
                    _ => out.extend([13, 17, 33, 255]),
                }
            }
        }
        render::encode_png(w, h, &out)
    }

    /// Delete derived zoom tiles when the cache is over its limit; surfaces stay.
    pub fn trim_cache(&self, limit_bytes: u64) -> u64 {
        fn size(p: &Path) -> u64 {
            std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { size(&e.path()) } else { e.metadata().map_or(0, |m| m.len()) }).sum()
        }
        let total = size(&self.cache);
        if total > limit_bytes {
            for d in self.dimensions() {
                for z in 1..=MAX_ZOOM {
                    std::fs::remove_dir_all(self.cache.join(&d.key).join(format!("z{z}"))).ok();
                }
            }
            return size(&self.cache);
        }
        total
    }
}

fn region_pos(name: &str) -> Option<(i32, i32)> {
    let mut p = name.strip_prefix("r.")?.strip_suffix(".mca")?.split('.');
    let r = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    p.next().is_none().then_some(r)
}

fn find_regions(dir: &Path, rel: String, depth: u32, out: &mut Vec<(String, PathBuf)>) {
    let region = dir.join("region");
    if region.is_dir() && std::fs::read_dir(&region).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| region_pos(&e.file_name().to_string_lossy()).is_some()))) {
        out.push((rel.clone(), region));
    }
    if depth >= 6 {
        return;
    }
    let mut subs: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    subs.sort();
    for n in subs {
        if ["region", "entities", "poi", "playerdata", "players", "stats", "advancements", "datapacks", "data"].contains(&n.as_str()) {
            continue;
        }
        let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") };
        find_regions(&dir.join(&n), r, depth + 1, out);
    }
}

fn dimension_id(rel: &str) -> String {
    match rel {
        "" => "minecraft:overworld".into(),
        "DIM-1" => "minecraft:the_nether".into(),
        "DIM1" => "minecraft:the_end".into(),
        _ => match rel.strip_prefix("dimensions/").and_then(|r| r.split_once('/')) {
            Some((ns, p)) => format!("{ns}:{p}"),
            None => format!("legacy:{rel}"),
        },
    }
}

#[cfg(test)]
mod tests;
