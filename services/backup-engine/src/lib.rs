//! ZMF WorldSafe V1 — verified ZIP backups and non-destructive restores.
//!
//! The caller is responsible for quiescing the server (`save-off`, `save-all flush`).
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use zmf_security::{extract_zip, sha256_file, ExtractLimits};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Backup {
    pub id: String,
    pub server_id: String,
    pub created_at: String,
    /// manual, scheduled, pre-update, pre-content, pre-config, pre-restore, pre-import
    pub reason: String,
    pub note: String,
    pub mc_version: String,
    pub files: usize,
    pub bytes: u64,
    pub sha256: String,
}

/// Re-downloadable or transient top-level entries that are not part of a backup.
const SKIP: &[&str] = &["libraries", "versions", "cache", "logs", "crash-reports", "bundler", ".buildtools", ".fabric", ".quilt", ".paper-remapped"];

fn skip(rel: &str) -> bool {
    SKIP.contains(&rel) || rel.ends_with(".part") || rel.rsplit('/').next() == Some("session.lock")
}

fn walk(root: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for e in std::fs::read_dir(root.join(rel))? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let t = e.file_type()?;
        if skip(&r) || t.is_symlink() {
            continue;
        }
        if t.is_dir() {
            out.push((format!("{r}/"), e.path()));
            walk(root, &r, out)?;
        } else {
            out.push((r, e.path()));
        }
    }
    Ok(())
}

/// Write a folder to a ZIP. Returns the number of files. Region files are stored
/// uncompressed because their chunks are already compressed.
pub fn zip_dir(root: &Path, dest: &Path, progress: &dyn Fn(f32)) -> Result<usize> {
    let mut list = vec![];
    walk(root, "", &mut list)?;
    let mut z = zip::ZipWriter::new(BufWriter::new(File::create(dest)?));
    let base = zip::write::SimpleFileOptions::default().large_file(true).unix_permissions(0o644);
    let total = list.len().max(1);
    let mut n = 0;
    for (i, (rel, path)) in list.iter().enumerate() {
        if rel.ends_with('/') {
            z.add_directory(rel.trim_end_matches('/'), base)?;
            continue;
        }
        let mut f = match File::open(path) {
            Ok(f) => f,
            // Deleted between listing and copying (temporary files of a running server).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {rel}")),
        };
        let stored = [".mca", ".mcc", ".zip", ".jar", ".png", ".gz"].iter().any(|x| rel.ends_with(x));
        z.start_file(rel, base.compression_method(if stored { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated }))?;
        std::io::copy(&mut f, &mut z).with_context(|| format!("reading {rel}"))?;
        n += 1;
        if i % 50 == 0 {
            progress(i as f32 / total as f32);
        }
    }
    z.finish()?.flush()?;
    Ok(n)
}

fn zip_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.zip"))
}

pub fn path_of(dir: &Path, id: &str) -> Result<PathBuf> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        bail!("invalid backup id");
    }
    let p = zip_path(dir, id);
    if !p.is_file() {
        bail!("backup not found");
    }
    Ok(p)
}

/// Create a backup. It is listed only after the finished archive has been read back.
pub fn create(server_dir: &Path, dir: &Path, server_id: &str, mc: &str, reason: &str, note: &str, progress: &dyn Fn(f32)) -> Result<Backup> {
    std::fs::create_dir_all(dir)?;
    let now = chrono::Local::now();
    let mut id = now.format("%Y%m%d-%H%M%S").to_string();
    let mut k = 1;
    while zip_path(dir, &id).exists() {
        k += 1;
        id = format!("{}-{k}", now.format("%Y%m%d-%H%M%S"));
    }
    let tmp = dir.join(format!("{id}.part"));
    let result = (|| {
        let files = zip_dir(server_dir, &tmp, progress)?;
        test_archive(&tmp)?;
        let b = Backup { id: id.clone(), server_id: server_id.into(), created_at: now.to_rfc3339(), reason: reason.into(), note: note.into(), mc_version: mc.into(), files, bytes: std::fs::metadata(&tmp)?.len(), sha256: sha256_file(&tmp)? };
        std::fs::rename(&tmp, zip_path(dir, &id))?;
        std::fs::write(dir.join(format!("{id}.json")), serde_json::to_vec_pretty(&b)?)?;
        Ok(b)
    })();
    if result.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    result
}

/// Read every entry, which checks its CRC.
fn test_archive(p: &Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(p)?))?;
    let mut sink = [0u8; 65536];
    for i in 0..z.len() {
        let mut e = z.by_index(i)?;
        while e.read(&mut sink).with_context(|| "archive is damaged")? > 0 {}
    }
    Ok(())
}

pub fn list(dir: &Path) -> Vec<Backup> {
    let mut v: Vec<Backup> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .filter(|b: &Backup| zip_path(dir, &b.id).exists())
        .collect();
    v.sort_by(|a, b| b.id.cmp(&a.id));
    v
}

pub fn verify(dir: &Path, id: &str) -> Result<()> {
    let p = path_of(dir, id)?;
    let b = list(dir).into_iter().find(|b| b.id == id).context("backup record missing")?;
    if sha256_file(&p)? != b.sha256 {
        bail!("backup does not match its recorded checksum");
    }
    test_archive(&p)
}

pub fn delete(dir: &Path, id: &str) -> Result<()> {
    std::fs::remove_file(path_of(dir, id)?)?;
    std::fs::remove_file(dir.join(format!("{id}.json"))).ok();
    Ok(())
}

/// Keep the newest `keep` scheduled backups. Manual and safety backups are never pruned.
pub fn prune(dir: &Path, keep: usize) -> Vec<String> {
    list(dir).into_iter().filter(|b| b.reason == "scheduled").skip(keep.max(1)).filter(|b| delete(dir, &b.id).is_ok()).map(|b| b.id).collect()
}

/// Restore into `server_dir`. The backup is only read; everything it replaces is moved to
/// `aside`, and moved back if the restore fails. Files absent from the backup stay in place.
pub fn restore(dir: &Path, id: &str, server_dir: &Path, aside: &Path) -> Result<()> {
    verify(dir, id)?;
    let staging = server_dir.with_extension("restoring");
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    extract_zip(&path_of(dir, id)?, &staging, "", &ExtractLimits::default())?;
    let names: Vec<_> = std::fs::read_dir(&staging)?.collect::<std::io::Result<Vec<_>>>()?.into_iter().map(|e| e.file_name()).collect();
    let r = swap_in(&staging, server_dir, aside, &names);
    std::fs::remove_dir_all(&staging).ok();
    r
}

/// Move `names` from `from` into `to`, preserving what they replace in `aside`.
pub fn swap_in(from: &Path, to: &Path, aside: &Path, names: &[std::ffi::OsString]) -> Result<()> {
    std::fs::create_dir_all(aside)?;
    let (mut moved, mut placed) = (vec![], vec![]);
    let r = (|| -> Result<()> {
        for n in names {
            if to.join(n).exists() {
                std::fs::rename(to.join(n), aside.join(n)).with_context(|| format!("moving {} aside", n.to_string_lossy()))?;
                moved.push(n);
            }
            std::fs::rename(from.join(n), to.join(n))?;
            placed.push(n);
        }
        Ok(())
    })();
    if r.is_err() {
        for n in placed {
            let p = to.join(n);
            if p.is_dir() { std::fs::remove_dir_all(p).ok() } else { std::fs::remove_file(p).ok() };
        }
        for n in moved {
            std::fs::rename(aside.join(n), to.join(n)).ok();
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let (s, b) = (t.path().join("server"), t.path().join("backups"));
        std::fs::create_dir_all(s.join("world/region")).unwrap();
        std::fs::create_dir_all(s.join("libraries")).unwrap();
        std::fs::write(s.join("world/level.dat"), "original").unwrap();
        std::fs::write(s.join("world/region/r.0.0.mca"), vec![7u8; 10000]).unwrap();
        std::fs::write(s.join("libraries/big.jar"), "x").unwrap();
        (t, s, b)
    }

    #[test]
    fn round_trip_keeps_replaced_world() {
        let (t, s, b) = setup();
        let k = create(&s, &b, "id", "1.21", "manual", "", &|_| {}).unwrap();
        assert_eq!(k.files, 2, "libraries are not backed up");
        std::fs::write(s.join("world/level.dat"), "changed").unwrap();
        std::fs::write(s.join("world/new.txt"), "new").unwrap();
        let aside = t.path().join("aside");
        restore(&b, &k.id, &s, &aside).unwrap();
        assert_eq!(std::fs::read_to_string(s.join("world/level.dat")).unwrap(), "original");
        assert!(!s.join("world/new.txt").exists());
        assert_eq!(std::fs::read_to_string(aside.join("world/level.dat")).unwrap(), "changed");
        assert!(s.join("libraries/big.jar").exists());
        verify(&b, &k.id).unwrap();
    }

    #[test]
    fn damaged_backup_is_refused_and_world_untouched() {
        let (t, s, b) = setup();
        let k = create(&s, &b, "id", "1.21", "manual", "", &|_| {}).unwrap();
        let p = path_of(&b, &k.id).unwrap();
        let mut d = std::fs::read(&p).unwrap();
        d[200] ^= 0xff;
        std::fs::write(&p, d).unwrap();
        assert!(restore(&b, &k.id, &s, &t.path().join("aside")).is_err());
        assert_eq!(std::fs::read_to_string(s.join("world/level.dat")).unwrap(), "original");
        assert!(path_of(&b, "../x").is_err());
    }

    #[test]
    fn retention_only_prunes_scheduled() {
        let (_t, s, b) = setup();
        create(&s, &b, "id", "1.21", "manual", "", &|_| {}).unwrap();
        for _ in 0..3 {
            create(&s, &b, "id", "1.21", "scheduled", "", &|_| {}).unwrap();
        }
        assert_eq!(prune(&b, 2).len(), 1);
        assert_eq!(list(&b).len(), 3);
    }
}
