//! ZMF VersionDNA V1 — release discovery, verified downloads and Java runtime selection.
mod java;
pub use java::JavaManager;

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha1::Digest;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
/// Oldest supported release.
pub const OLDEST: &str = "1.12";

/// Progress callback: message, fraction (when the total is known).
pub type Progress = Arc<dyn Fn(&str, Option<f32>) + Send + Sync>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub sha1: String,
    #[serde(rename = "releaseTime")]
    pub release_time: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub versions: Vec<VersionEntry>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Artifact {
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
struct RawMeta {
    downloads: std::collections::HashMap<String, Artifact>,
    #[serde(rename = "javaVersion")]
    java: Option<RawJava>,
}
#[derive(Clone, Debug, Deserialize)]
struct RawJava {
    #[serde(rename = "majorVersion")]
    major: u32,
}

#[derive(Clone, Debug)]
pub struct VersionMeta {
    pub server: Option<Artifact>,
    pub java_major: u32,
}

/// Compare dotted release ids numerically (1.12.2 < 1.20 < 26.1).
pub fn cmp_versions(a: &str, b: &str) -> Ordering {
    let p = |s: &str| -> Vec<u32> {
        s.split(['.', '-', '+']).map_while(|x| x.parse().ok()).collect()
    };
    let (mut x, mut y) = (p(a), p(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x.cmp(&y)
}

pub fn at_least(v: &str, min: &str) -> bool {
    cmp_versions(v, min) != Ordering::Less
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha512,
    Md5,
}

#[derive(Clone)]
pub struct Versions {
    pub http: reqwest::Client,
    cache: PathBuf,
}

impl Versions {
    pub fn new(cache: PathBuf, user_agent: &str) -> Result<Self> {
        std::fs::create_dir_all(&cache)?;
        let http = reqwest::Client::builder()
            .user_agent(user_agent)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self { http, cache })
    }

    /// GET text with an on-disk cache; a stale copy is used when the network fails.
    pub async fn cached_text(&self, url: &str, ttl: Duration) -> Result<String> {
        let mut h = sha1::Sha1::new();
        h.update(url.as_bytes());
        let path = self.cache.join(hex::encode(h.finalize()));
        let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok());
        if age.is_some_and(|a| a < ttl) {
            if let Ok(s) = std::fs::read_to_string(&path) {
                return Ok(s);
            }
        }
        // With an older copy at hand, use that instead of making people wait.
        let limit = if path.exists() { 1 } else { 3 };
        let mut tries = 0;
        let fresh = loop {
            let r = async { self.http.get(url).send().await?.error_for_status()?.text().await }.await;
            tries += 1;
            match r {
                // The connection failed, or the service is briefly down: one hiccup should not reach the user.
                Err(e) if tries < limit && e.status().is_none_or(|s| s.is_server_error()) => tokio::time::sleep(Duration::from_secs(tries)).await,
                r => break r,
            }
        };
        match fresh {
            Ok(s) => {
                std::fs::write(&path, &s).ok();
                Ok(s)
            }
            // A 404 is an answer, not an outage: do not serve stale data for it.
            Err(e) if e.status().is_some_and(|s| s.is_client_error()) => Err(e).with_context(|| format!("request to {url}")),
            Err(e) => std::fs::read_to_string(&path).map_err(|_| e).with_context(|| format!("request to {url}")),
        }
    }

    pub async fn cached_json<T: serde::de::DeserializeOwned>(&self, url: &str, ttl: Duration) -> Result<T> {
        let s = self.cached_text(url, ttl).await?;
        serde_json::from_str(&s).with_context(|| format!("unexpected response from {url}"))
    }

    /// Official versions, newest first, from 1.12 onward.
    pub async fn list(&self, snapshots: bool) -> Result<Vec<VersionEntry>> {
        let m: Manifest = self.cached_json(MANIFEST_URL, Duration::from_secs(3600)).await?;
        let oldest = m.versions.iter().find(|v| v.id == OLDEST).context("1.12 missing from manifest")?.release_time.clone();
        Ok(m.versions
            .into_iter()
            .filter(|v| v.release_time >= oldest && (v.kind == "release" || (snapshots && v.kind == "snapshot")))
            .collect())
    }

    pub async fn meta(&self, id: &str) -> Result<VersionMeta> {
        let all = self.list(true).await?;
        let e = all.iter().find(|v| v.id == id).with_context(|| format!("'{id}' is not an official Minecraft version"))?;
        let raw: RawMeta = self.cached_json(&e.url, Duration::from_secs(86400)).await?;
        Ok(VersionMeta {
            server: raw.downloads.get("server").cloned(),
            java_major: raw.java.map_or(8, |j| j.major),
        })
    }

    /// Download to `dest` through a temporary file; the final name only appears after verification.
    pub async fn download(&self, url: &str, dest: &Path, expect: Option<(Hash, &str)>, progress: &Progress) -> Result<()> {
        let label = dest.file_name().unwrap_or_default().to_string_lossy().to_string();
        let mut last = None;
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(2 * attempt)).await;
            }
            match self.download_once(url, dest, expect, progress, &label).await {
                Ok(()) => return Ok(()),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap()).with_context(|| format!("downloading {label}"))
    }

    async fn download_once(&self, url: &str, dest: &Path, expect: Option<(Hash, &str)>, progress: &Progress, label: &str) -> Result<()> {
        if let Some(p) = dest.parent() {
            tokio::fs::create_dir_all(p).await?;
        }
        let tmp = dest.with_file_name(format!("{label}.part"));
        let resp = self.http.get(url).send().await?.error_for_status()?;
        let total = resp.content_length();
        let mut file = tokio::fs::File::create(&tmp).await?;
        let mut hasher = expect.map(|(k, _)| Hasher::new(k));
        let (mut got, mut shown) = (0u64, 0u64);
        let mut s = resp.bytes_stream();
        while let Some(chunk) = s.next().await {
            let chunk = chunk?;
            if let Some(h) = &mut hasher {
                h.update(&chunk);
            }
            file.write_all(&chunk).await?;
            got += chunk.len() as u64;
            if got - shown > 2 << 20 {
                shown = got;
                progress(&format!("Downloading {label}"), total.map(|t| got as f32 / t.max(1) as f32));
            }
        }
        file.flush().await?;
        drop(file);
        if let Some(t) = total {
            if t != got {
                bail!("download was cut off ({got} of {t} bytes)");
            }
        }
        if let (Some(h), Some((_, want))) = (hasher, expect) {
            let have = h.finish();
            if !have.eq_ignore_ascii_case(want.trim()) {
                tokio::fs::remove_file(&tmp).await.ok();
                bail!("checksum mismatch for {label}: expected {want}, got {have}");
            }
        }
        tokio::fs::rename(&tmp, dest).await?;
        progress(&format!("Verified {label}"), Some(1.0));
        Ok(())
    }
}

enum Hasher {
    S1(sha1::Sha1),
    S256(sha2::Sha256),
    S512(sha2::Sha512),
    M(md5::Md5),
}
impl Hasher {
    fn new(k: Hash) -> Self {
        match k {
            Hash::Sha1 => Self::S1(Default::default()),
            Hash::Sha256 => Self::S256(Default::default()),
            Hash::Sha512 => Self::S512(Default::default()),
            Hash::Md5 => Self::M(Default::default()),
        }
    }
    fn update(&mut self, d: &[u8]) {
        match self {
            Self::S1(h) => h.update(d),
            Self::S256(h) => h.update(d),
            Self::S512(h) => h.update(d),
            Self::M(h) => h.update(d),
        }
    }
    fn finish(self) -> String {
        match self {
            Self::S1(h) => hex::encode(h.finalize()),
            Self::S256(h) => hex::encode(h.finalize()),
            Self::S512(h) => hex::encode(h.finalize()),
            Self::M(h) => hex::encode(h.finalize()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordering() {
        let mut v = vec!["26.1", "1.12.2", "1.9", "1.21.11", "1.12", "26.1.1", "1.20"];
        v.sort_by(|a, b| cmp_versions(a, b));
        assert_eq!(v, ["1.9", "1.12", "1.12.2", "1.20", "1.21.11", "26.1", "26.1.1"]);
        assert!(at_least("1.16", "1.16.0") && !at_least("1.12.2", "1.13"));
    }
}
