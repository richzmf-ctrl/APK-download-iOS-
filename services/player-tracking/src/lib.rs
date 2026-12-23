//! ZMF PlayerVision V1 — positions, player records and skin heads.
//!
//! Live positions come from `data get entity` answers printed by the running server
//! (Minecraft 1.13+). Older servers have no read-only equivalent, so they report the last
//! position the server itself saved, labelled `last_saved`.
use anyhow::{Context, Result};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use zmf_worldvision::{nbt, nbt::Nbt, render};

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Pos(String, [f64; 3]),
    Rotation(String, [f32; 2]),
    Dimension(String, String),
}

/// Console commands that query one player without affecting them.
pub fn queries(name: &str) -> [String; 3] {
    ["Pos", "Rotation", "Dimension"].map(|p| format!("data get entity {name} {p}"))
}

pub fn dimension_name(raw: &str) -> String {
    match raw {
        "0" => "minecraft:overworld".into(),
        "-1" => "minecraft:the_nether".into(),
        "1" => "minecraft:the_end".into(),
        s if s.contains(':') => s.into(),
        s => format!("legacy:DIM{s}"),
    }
}

/// Parse the message part of a console line. The answer's shape identifies the query.
pub fn parse_reply(msg: &str) -> Option<Reply> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^([A-Za-z0-9_]{1,16}) has the following entity data: (.+)$").unwrap());
    let c = re.captures(msg.trim())?;
    let (name, v) = (c[1].to_string(), c[2].trim().to_string());
    if let Some(l) = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        let n: Vec<f64> = l.split(',').filter_map(|x| x.trim().trim_end_matches(['d', 'f']).parse().ok()).collect();
        return match n[..] {
            [x, y, z] => Some(Reply::Pos(name, [x, y, z])),
            [a, b] => Some(Reply::Rotation(name, [a as f32, b as f32])),
            _ => None,
        };
    }
    let d = v.trim_matches('"');
    (v.starts_with('"') || v.parse::<i32>().is_ok()).then(|| Reply::Dimension(name, dimension_name(d)))
}

/// First existing folder among the pre-26 and 26.x layouts.
fn dir(world: &Path, old: &str, new: &str) -> PathBuf {
    let n = world.join("players").join(new);
    if n.is_dir() { n } else { world.join(old) }
}

fn valid_uuid(u: &str) -> bool {
    u.len() == 36 && u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// uuid → name from the server's own cache.
pub fn known_names(server: &Path) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for f in ["usercache.json", "whitelist.json", "ops.json"] {
        let Some(v) = std::fs::read(server.join(f)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        for e in v.as_array().into_iter().flatten() {
            if let (Some(u), Some(n)) = (e["uuid"].as_str(), e["name"].as_str()) {
                m.insert(u.to_lowercase(), n.to_string());
            }
        }
    }
    m
}

#[derive(Clone, Debug, Serialize)]
pub struct Saved {
    pub uuid: String,
    pub pos: [f64; 3],
    pub yaw: Option<f32>,
    pub dimension: String,
    /// Unix milliseconds of the save.
    pub saved: i64,
}

/// Positions the server last wrote to player data files.
pub fn last_saved(world: &Path) -> Vec<Saved> {
    std::fs::read_dir(dir(world, "playerdata", "data")).into_iter().flatten().flatten().filter_map(|e| read_saved(&e.path())).collect()
}

fn read_saved(p: &Path) -> Option<Saved> {
    let uuid = p.file_name()?.to_str()?.strip_suffix(".dat")?.to_lowercase();
    if !valid_uuid(&uuid) {
        return None;
    }
    let saved = std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
    let n = nbt::read_file(p).ok()?;
    let pos: Vec<f64> = n.get("Pos")?.list().iter().filter_map(Nbt::f64).collect();
    let dimension = match n.get("Dimension") {
        Some(Nbt::Str(s)) => dimension_name(s),
        Some(v) => dimension_name(&v.i64()?.to_string()),
        None => "minecraft:overworld".into(),
    };
    Some(Saved { uuid, pos: pos.try_into().ok()?, yaw: n.get("Rotation").and_then(|r| r.list().first()?.f64()).map(|v| v as f32), dimension, saved })
}

/// Everything the server has on disk about one player. Absent data is null, never guessed.
pub fn detail(world: &Path, uuid: &str) -> Result<Value> {
    anyhow::ensure!(valid_uuid(uuid), "invalid player id");
    let file = |old, new, ext: &str| dir(world, old, new).join(format!("{uuid}.{ext}"));
    let p = file("playerdata", "data", "dat");
    let data = nbt::read_file(&p).ok();
    let items = |k: &str| -> Value {
        let Some(l) = data.as_ref().and_then(|d| d.get(k)) else { return Value::Null };
        l.list()
            .iter()
            .map(|i| json!({
                "slot": i.get("Slot").and_then(Nbt::i64),
                "id": i.get("id").and_then(Nbt::str),
                "count": i.get("count").or(i.get("Count")).and_then(Nbt::i64),
            }))
            .collect()
    };
    let num = |k: &str| data.as_ref().and_then(|d| d.get(k)).and_then(Nbt::f64);
    let read = |p: PathBuf| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let stats = read(file("stats", "stats", "json"));
    let stat = |new: &[&str], old: &str| -> Option<u64> {
        let s = stats.as_ref()?;
        let c = &s["stats"]["minecraft:custom"];
        if c.is_object() || s["stats"].is_object() {
            return Some(new.iter().find_map(|k| c[format!("minecraft:{k}")].as_u64()).unwrap_or(0));
        }
        Some(s[old].as_u64().unwrap_or(0))
    };
    let adv = read(file("advancements", "advancements", "json")).and_then(|a| {
        let mut v: Vec<String> = a.as_object()?.iter().filter(|(k, v)| v["done"] == true && !k.contains("recipes/")).map(|(k, _)| k.clone()).collect();
        v.sort();
        Some(v)
    });
    let saved = read_saved(&p);
    Ok(json!({
        "uuid": uuid,
        "health": num("Health"), "food": num("foodLevel"), "xp_level": num("XpLevel"),
        "game_mode": num("playerGameType"),
        "inventory": items("Inventory"), "ender_chest": items("EnderItems"),
        "last_position": saved.as_ref().map(|s| json!({"x": s.pos[0], "y": s.pos[1], "z": s.pos[2], "dimension": s.dimension})),
        "data_saved": saved.map(|s| s.saved),
        "deaths": stat(&["deaths"], "stat.deaths"),
        "play_ticks": stat(&["play_time", "play_one_minute"], "stat.playOneMinute"),
        "mob_kills": stat(&["mob_kills"], "stat.mobKills"),
        "advancements": adv,
    }))
}

/// Skin heads from Mojang's session service, cached on disk for a day.
pub struct Heads {
    http: reqwest::Client,
    cache: PathBuf,
}

impl Heads {
    pub fn new(http: reqwest::Client, cache: PathBuf) -> Self {
        std::fs::create_dir_all(&cache).ok();
        Self { http, cache }
    }

    /// 64×64 PNG. An error means the real skin is unavailable; clients show a neutral icon.
    pub async fn get(&self, uuid: &str) -> Result<Vec<u8>> {
        anyhow::ensure!(valid_uuid(uuid), "invalid player id");
        let path = self.cache.join(format!("{uuid}.png"));
        let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).is_some_and(|a| a.as_secs() < 86400);
        if fresh {
            return Ok(std::fs::read(&path)?);
        }
        match self.fetch(uuid).await {
            Ok(b) => {
                std::fs::write(&path, &b).ok();
                Ok(b)
            }
            Err(e) => std::fs::read(&path).map_err(|_| e),
        }
    }

    async fn fetch(&self, uuid: &str) -> Result<Vec<u8>> {
        let url = format!("https://sessionserver.mojang.com/session/minecraft/profile/{}", uuid.replace('-', ""));
        let r = self.http.get(url).send().await?.error_for_status()?;
        anyhow::ensure!(r.status() != 204, "no Minecraft account has this id");
        let v: Value = r.json().await?;
        let b64 = v["properties"].as_array().into_iter().flatten().find(|p| p["name"] == "textures").and_then(|p| p["value"].as_str()).context("profile without textures")?;
        let tex: Value = serde_json::from_slice(&base64(b64).context("bad profile")?)?;
        let skin = tex["textures"]["SKIN"]["url"].as_str().context("player uses the default skin")?;
        let skin = skin.replacen("http://", "https://", 1);
        anyhow::ensure!(skin.starts_with("https://textures.minecraft.net/"), "unexpected skin host");
        let png = self.http.get(skin).send().await?.error_for_status()?.bytes().await?;
        crop_head(&png)
    }
}

pub fn crop_head(skin: &[u8]) -> Result<Vec<u8>> {
    let (w, h, px) = render::decode_png(skin)?;
    anyhow::ensure!(w >= 64 && h >= w / 2 && px.len() == w * h * 4, "unexpected skin size");
    let s = w / 64;
    // Old half-height skins may fill the unused hat area with a solid colour. Like the game,
    // ignore that layer unless part of it is transparent.
    let hat_used = h >= w || (0..w / 2).any(|y| (w / 2..w).any(|x| px[(y * w + x) * 4 + 3] < 128));
    let mut out = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            let at = |ox: usize| {
                let i = ((8 * s + y * s / 8) * w + ox * s + x * s / 8) * 4;
                [px[i], px[i + 1], px[i + 2], px[i + 3]]
            };
            let hat = at(40);
            let face = at(8);
            out.extend(if hat_used && hat[3] > 127 { [hat[0], hat[1], hat[2], 255] } else { [face[0], face[1], face[2], 255] });
        }
    }
    render::encode_png(64, 64, &out)
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (vec![], 0u32, 0);
    for b in s.bytes().filter(|b| *b != b'=' && !b.is_ascii_whitespace()) {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replies() {
        let p = |s| parse_reply(s);
        assert_eq!(p("Steve has the following entity data: [1.5d, 64.0d, -20.25d]"), Some(Reply::Pos("Steve".into(), [1.5, 64.0, -20.25])));
        assert_eq!(p("Steve has the following entity data: [90.0f, 1.5f]"), Some(Reply::Rotation("Steve".into(), [90.0, 1.5])));
        assert_eq!(p("Steve has the following entity data: \"minecraft:the_end\""), Some(Reply::Dimension("Steve".into(), "minecraft:the_end".into())));
        assert_eq!(p("Steve has the following entity data: -1"), Some(Reply::Dimension("Steve".into(), "minecraft:the_nether".into())));
        // Chat cannot impersonate an answer.
        assert_eq!(p("<Eve> Steve has the following entity data: [0d, 0d, 0d]"), None);
    }
    #[test]
    fn opaque_hat_of_old_skins_is_ignored() {
        let mut px = [0u8, 0, 0, 255].repeat(64 * 32);
        for y in 8..16 {
            for x in 8..16 {
                px[(y * 64 + x) * 4..][..3].copy_from_slice(&[200, 100, 50]);
            }
        }
        let head = render::decode_png(&crop_head(&render::encode_png(64, 32, &px).unwrap()).unwrap()).unwrap().2;
        assert_eq!(head[..4], [200, 100, 50, 255]);
    }
    #[test]
    fn head() {
        let mut px = vec![0u8; 64 * 64 * 4];
        for y in 8..16 {
            for x in 8..16 {
                px[(y * 64 + x) * 4..][..4].copy_from_slice(&[200, 100, 50, 255]);
            }
        }
        px[(8 * 64 + 40) * 4..][..4].copy_from_slice(&[1, 2, 3, 255]);
        let (w, h, o) = render::decode_png(&crop_head(&render::encode_png(64, 64, &px).unwrap()).unwrap()).unwrap();
        assert_eq!((w, h), (64, 64));
        assert_eq!(o[..4], [1, 2, 3, 255]);
        assert_eq!(o[o.len() - 4..], [200, 100, 50, 255]);
    }
    #[test]
    fn saved_player() {
        let t = tempdir();
        let c = |v: Vec<(&str, Nbt)>| Nbt::Compound(v.into_iter().map(|(k, v)| (k.into(), v)).collect());
        let n = c(vec![("Pos", Nbt::List(vec![Nbt::Double(1.0), Nbt::Double(2.0), Nbt::Double(3.0)])), ("Dimension", Nbt::Int(-1)), ("Inventory", Nbt::List(vec![c(vec![("id", Nbt::Str("minecraft:dirt".into())), ("Count", Nbt::Byte(5)), ("Slot", Nbt::Byte(0))])]))]);
        let u = "069a79f4-44e9-4726-a5be-fca90e38aaf5";
        std::fs::create_dir_all(t.join("playerdata")).unwrap();
        std::fs::write(t.join("playerdata").join(format!("{u}.dat")), nbt::write::to_bytes(&n)).unwrap();
        let s = last_saved(&t);
        assert_eq!((s[0].pos, s[0].dimension.as_str()), ([1.0, 2.0, 3.0], "minecraft:the_nether"));
        let d = detail(&t, u).unwrap();
        assert_eq!(d["inventory"][0]["count"], 5);
        assert!(d["deaths"].is_null(), "missing statistics are not invented");
        assert!(detail(&t, "../../etc").is_err());
        std::fs::remove_dir_all(t).ok();
    }
    fn tempdir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("zmf-pt-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
