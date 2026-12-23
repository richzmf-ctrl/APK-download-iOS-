//! Managed Temurin runtimes, one directory per major version.
use crate::{Hash, Progress, Versions};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone)]
pub struct JavaManager {
    root: PathBuf,
    versions: Versions,
    lock: std::sync::Arc<tokio::sync::Mutex<()>>,
}

#[derive(Deserialize)]
struct Asset {
    binary: Binary,
}
#[derive(Deserialize)]
struct Binary {
    package: Package,
}
#[derive(Deserialize)]
struct Package {
    link: String,
    checksum: String,
    name: String,
}
#[derive(Deserialize)]
struct Available {
    available_lts_releases: Vec<u32>,
}

const EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };

impl JavaManager {
    pub fn new(root: PathBuf, versions: Versions) -> Self {
        Self { root, versions, lock: Default::default() }
    }

    /// Path to a Java executable for `major`, installing it when needed.
    pub async fn ensure(&self, major: u32, progress: &Progress) -> Result<PathBuf> {
        let _g = self.lock.lock().await;
        if let Some(p) = self.managed(major) {
            return Ok(p);
        }
        if let Some(p) = system_java(major).await {
            return Ok(p);
        }
        // Prefer the exact release; a retired non-LTS release falls back to the next LTS.
        let mut tried = vec![major];
        match self.install(major, progress).await {
            Ok(p) => return Ok(p),
            Err(e) => tracing::warn!("Java {major}: {e:#}"),
        }
        let avail: Available = self
            .versions
            .cached_json("https://api.adoptium.net/v3/info/available_releases", Duration::from_secs(86400))
            .await
            .context("looking up Java releases")?;
        // Java 8-era code does not run on 9+, so 8 has no substitute.
        if major != 8 {
            if let Some(next) = avail.available_lts_releases.iter().copied().filter(|m| *m > major).min() {
                tried.push(next);
                if let Some(p) = self.managed(next) {
                    return Ok(p);
                }
                if let Ok(p) = self.install(next, progress).await {
                    return Ok(p);
                }
            }
        }
        bail!("no Java runtime available for this computer (tried {tried:?})")
    }

    /// Like `ensure`, but with a compiler. Only needed to build Spigot.
    pub async fn ensure_jdk(&self, major: u32, progress: &Progress) -> Result<PathBuf> {
        let _g = self.lock.lock().await;
        let dir = format!("{major}-jdk");
        match find_java(&self.root.join(&dir), 0) {
            Some(p) => Ok(p),
            None => self.install_as(major, &["jdk"], &dir, progress).await,
        }
    }

    fn managed(&self, major: u32) -> Option<PathBuf> {
        find_java(&self.root.join(major.to_string()), 0)
    }

    async fn install(&self, major: u32, progress: &Progress) -> Result<PathBuf> {
        self.install_as(major, &["jre", "jdk"], &major.to_string(), progress).await
    }

    async fn install_as(&self, major: u32, images: &[&str], dir: &str, progress: &Progress) -> Result<PathBuf> {
        let os = match std::env::consts::OS {
            "macos" => "mac",
            o => o,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            a => a,
        };
        let mut found = None;
        for image in images {
            let url = format!("https://api.adoptium.net/v3/assets/latest/{major}/hotspot?os={os}&architecture={arch}&image_type={image}&vendor=eclipse");
            if let Ok(a) = self.versions.cached_json::<Vec<Asset>>(&url, Duration::from_secs(86400)).await {
                if let Some(a) = a.into_iter().next() {
                    found = Some(a.binary.package);
                    break;
                }
            }
        }
        let pkg = found.with_context(|| format!("no Temurin build of Java {major} for {os}/{arch}"))?;
        progress(&format!("Installing Java {major}"), None);
        std::fs::create_dir_all(&self.root)?;
        let archive = self.root.join(&pkg.name);
        self.versions.download(&pkg.link, &archive, Some((Hash::Sha256, &pkg.checksum)), progress).await?;
        let (dest, staging) = (self.root.join(dir), self.root.join(format!("{dir}.tmp")));
        let a2 = archive.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if staging.exists() {
                std::fs::remove_dir_all(&staging)?;
            }
            std::fs::create_dir_all(&staging)?;
            let f = std::fs::File::open(&a2)?;
            if a2.extension().is_some_and(|e| e == "zip") {
                zip::ZipArchive::new(f)?.extract(&staging)?;
            } else {
                tar::Archive::new(flate2::read::GzDecoder::new(f)).unpack(&staging)?;
            }
            if dest.exists() {
                std::fs::remove_dir_all(&dest)?;
            }
            std::fs::rename(&staging, &dest)?;
            Ok(())
        })
        .await??;
        std::fs::remove_file(&archive).ok();
        find_java(&self.root.join(dir), 0).context("Java archive did not contain an executable")
    }
}

/// Locate bin/java at most five levels down (macOS nests it in Contents/Home).
fn find_java(dir: &Path, depth: u32) -> Option<PathBuf> {
    let here = dir.join("bin").join(EXE);
    if here.is_file() {
        return Some(here);
    }
    if depth > 4 {
        return None;
    }
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).find_map(|e| find_java(&e.path(), depth + 1))
}

async fn system_java(major: u32) -> Option<PathBuf> {
    let mut candidates = vec![];
    if let Ok(h) = std::env::var("JAVA_HOME") {
        candidates.push(PathBuf::from(h).join("bin").join(EXE));
    }
    candidates.push(PathBuf::from(EXE));
    for c in candidates {
        let Ok(out) = tokio::process::Command::new(&c).arg("-version").output().await else { continue };
        if parse_major(&String::from_utf8_lossy(&out.stderr)) == Some(major) {
            return Some(c);
        }
    }
    None
}

fn parse_major(s: &str) -> Option<u32> {
    let v = s.split("version \"").nth(1)?.split('"').next()?;
    let v = v.strip_prefix("1.").unwrap_or(v);
    v.split(['.', '-', '_', '+']).next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn major() {
        assert_eq!(super::parse_major("openjdk version \"1.8.0_402\""), Some(8));
        assert_eq!(super::parse_major("noise\nopenjdk version \"21.0.13.1\" 2026"), Some(21));
        assert_eq!(super::parse_major("openjdk version \"25\" 2025-09-16"), Some(25));
    }
}
