//! Modrinth modpacks (.mrpack).
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use zmf_versions::{Hash, Progress, Versions};

#[derive(Deserialize)]
struct Index {
    name: String,
    files: Vec<PackFile>,
    dependencies: HashMap<String, String>,
}
#[derive(Deserialize)]
struct PackFile {
    path: String,
    hashes: HashMap<String, String>,
    #[serde(default)]
    env: HashMap<String, String>,
    downloads: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PackInfo {
    pub name: String,
    pub mc_version: String,
    pub software: String,
    pub loader_version: Option<String>,
    pub server_files: usize,
}

/// Hosts the .mrpack specification allows files to come from.
const HOSTS: [&str; 4] = ["https://cdn.modrinth.com/", "https://github.com/", "https://raw.githubusercontent.com/", "https://gitlab.com/"];

fn index(pack: &Path) -> Result<Index> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(pack)?).context("not a modpack archive")?;
    let mut s = String::new();
    z.by_name("modrinth.index.json").context("only Modrinth .mrpack modpacks are supported")?.take(64 << 20).read_to_string(&mut s)?;
    Ok(serde_json::from_str(&s)?)
}

pub fn inspect(pack: &Path) -> Result<PackInfo> {
    let i = index(pack)?;
    let mc = i.dependencies.get("minecraft").context("modpack names no Minecraft version")?;
    let (software, loader) = [("fabric-loader", "fabric"), ("quilt-loader", "quilt"), ("neoforge", "neoforge"), ("forge", "forge")]
        .iter()
        .find_map(|(k, s)| i.dependencies.get(*k).map(|v| (*s, Some(v.clone()))))
        .unwrap_or(("vanilla", None));
    // Forge builds are published as "<minecraft>-<forge>".
    let loader_version = if software == "forge" { loader.map(|l| format!("{mc}-{l}")) } else { loader };
    Ok(PackInfo { name: i.name, mc_version: mc.clone(), software: software.into(), loader_version, server_files: i.files.iter().filter(|f| on_server(f)).count() })
}

fn on_server(f: &PackFile) -> bool {
    f.env.get("server").map(String::as_str) != Some("unsupported")
}

pub async fn install(net: &Versions, pack: &Path, dir: &Path, progress: &Progress) -> Result<usize> {
    let i = index(pack)?;
    let files: Vec<_> = i.files.iter().filter(|f| on_server(f)).collect();
    for (n, f) in files.iter().enumerate() {
        let url = f.downloads.iter().find(|u| HOSTS.iter().any(|h| u.starts_with(h))).with_context(|| format!("{} has no permitted download source", f.path))?;
        let hash = f.hashes.get("sha512").with_context(|| format!("{} has no checksum", f.path))?;
        let dest = zmf_security::safe_join(dir, &f.path)?;
        net.download(url, &dest, Some((Hash::Sha512, hash)), progress).await?;
        progress(&format!("Modpack file {}/{}", n + 1, files.len()), Some((n + 1) as f32 / files.len() as f32));
    }
    let (pack, dir) = (pack.to_path_buf(), dir.to_path_buf());
    tokio::task::spawn_blocking(move || -> Result<()> {
        for prefix in ["overrides/", "server-overrides/"] {
            zmf_security::extract_zip(&pack, &dir, prefix, &Default::default())?;
        }
        Ok(())
    })
    .await??;
    if files.is_empty() {
        bail!("this modpack has no server files");
    }
    Ok(files.len())
}
