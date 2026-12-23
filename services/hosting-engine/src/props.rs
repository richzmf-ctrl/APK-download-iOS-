//! server.properties editing that keeps comments, order and unknown keys.
use anyhow::{bail, Result};
use std::collections::BTreeMap;
use std::path::Path;
use zmf_versions::at_least;

pub fn read(dir: &Path) -> BTreeMap<String, String> {
    let s = std::fs::read(dir.join("server.properties")).unwrap_or_default();
    String::from_utf8_lossy(&s)
        .lines()
        .filter(|l| !l.trim_start().starts_with(['#', '!']))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), unescape(v.trim_start())))
        .collect()
}

fn unescape(v: &str) -> String {
    let mut out = String::new();
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('u') => {
                let h: String = it.by_ref().take(4).collect();
                out.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
            }
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

fn escape(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        match c {
            '\\' => out += "\\\\",
            ' '..='~' => out.push(c),
            c => c.encode_utf16(&mut [0; 2]).iter().for_each(|u| out += &format!("\\u{u:04x}")),
        }
    }
    out
}

pub fn write(dir: &Path, set: &BTreeMap<String, String>) -> Result<()> {
    let p = dir.join("server.properties");
    let old = String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default()).into_owned();
    let mut left = set.clone();
    let mut out: Vec<String> = old
        .lines()
        .map(|l| match l.split_once('=').filter(|_| !l.trim_start().starts_with('#')) {
            Some((k, _)) => match left.remove(k.trim()) {
                Some(v) => format!("{}={}", k.trim(), escape(&v)),
                None => l.to_string(),
            },
            None => l.to_string(),
        })
        .collect();
    out.extend(left.iter().map(|(k, v)| format!("{k}={}", escape(v))));
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, out.join("\n") + "\n")?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

/// Rules for changes made through the app. Keys the engine manages are refused.
pub fn validate(set: &BTreeMap<String, String>) -> Result<()> {
    for (k, v) in set {
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) {
            bail!("invalid property name");
        }
        if v.len() > 2000 || v.chars().any(|c| c.is_control()) {
            bail!("invalid value for {k}");
        }
        match k.as_str() {
            "server-port" => bail!("change the port in the server's connection settings"),
            "enable-rcon" | "rcon.port" | "rcon.password" => bail!("RCON stays off: the engine manages the server directly and RCON is unencrypted"),
            "online-mode" if !["true", "false"].contains(&v.as_str()) => bail!("online-mode must be true or false"),
            "level-name" if v.contains(['/', '\\']) || v.contains("..") || v.trim().is_empty() => bail!("invalid world folder name"),
            _ => {}
        }
    }
    Ok(())
}

/// Translate wizard values into what the selected release understands.
pub fn for_version(mc: &str, set: &mut BTreeMap<String, String>) {
    if let Some(t) = set.get_mut("level-type") {
        let t2 = t.trim_start_matches("minecraft:").to_lowercase();
        *t = match (t2.as_str(), at_least(mc, "1.19"), at_least(mc, "1.13")) {
            ("large_biomes" | "largebiomes", false, _) => "largeBiomes".into(),
            ("normal" | "default", true, _) => "minecraft:normal".into(),
            ("normal" | "default", false, _) => "default".into(),
            (o, true, _) => format!("minecraft:{o}"),
            (o, false, true) => o.into(),
            (o, false, false) => o.to_uppercase(),
        };
    }
    // Numeric before 1.14.
    if !at_least(mc, "1.14") {
        for (k, names) in [("gamemode", ["survival", "creative", "adventure", "spectator"]), ("difficulty", ["peaceful", "easy", "normal", "hard"])] {
            if let Some(v) = set.get_mut(k) {
                if let Some(i) = names.iter().position(|n| n == v) {
                    *v = i.to_string();
                }
            }
        }
    }
}

/// Game rules were renamed to snake_case ids in 1.21.11.
pub fn gamerule_name(mc: &str, rule: &str) -> String {
    if !at_least(mc, "1.21.11") {
        return rule.into();
    }
    match rule {
        "doDaylightCycle" => "advance_time".into(),
        "doWeatherCycle" => "advance_weather".into(),
        "doMobSpawning" => "spawn_mobs".into(),
        "doImmediateRespawn" => "immediate_respawn".into(),
        "doInsomnia" => "spawn_phantoms".into(),
        "doMobLoot" => "mob_drops".into(),
        "doTileDrops" => "block_drops".into(),
        r => r.chars().flat_map(|c| if c.is_uppercase() { vec!['_', c.to_ascii_lowercase()] } else { vec![c] }).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(v: &[(&str, &str)]) -> BTreeMap<String, String> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }
    #[test]
    fn edit_preserves_rest() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("server.properties"), "#c\nmotd=a\nother=1\n").unwrap();
        write(t.path(), &m(&[("motd", "Zoë §a=!"), ("new", "x")])).unwrap();
        let raw = std::fs::read_to_string(t.path().join("server.properties")).unwrap();
        assert_eq!(raw, "#c\nmotd=Zo\\u00eb \\u00a7a=!\nother=1\nnew=x\n");
        assert_eq!(read(t.path())["motd"], "Zoë §a=!");
    }
    #[test]
    fn rules() {
        assert!(validate(&m(&[("online-mode", "false")])).is_ok());
        assert!(validate(&m(&[("online-mode", "no")])).is_err());
        assert!(validate(&m(&[("enable-rcon", "true")])).is_err());
        assert!(validate(&m(&[("motd", "a\nenable-rcon=true")])).is_err());
        assert!(validate(&m(&[("pvp", "true")])).is_ok());
    }
    #[test]
    fn version_mapping() {
        for (v, t) in [("1.12.2", "FLAT"), ("1.16.5", "flat"), ("1.21", "minecraft:flat")] {
            let mut p = m(&[("level-type", "flat"), ("gamemode", "creative")]);
            for_version(v, &mut p);
            assert_eq!(p["level-type"], t);
            assert_eq!(p["gamemode"], if v == "1.12.2" { "1" } else { "creative" });
        }
        assert_eq!(gamerule_name("1.21.11", "keepInventory"), "keep_inventory");
        assert_eq!(gamerule_name("1.20", "keepInventory"), "keepInventory");
    }
}
