//! Path confinement, secret handling and validation of anything that reaches a process.
use anyhow::{bail, Context, Result};
use rand::Rng;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

/// 256-bit bearer token. Only its SHA-256 is stored.
pub fn new_token() -> String {
    hex::encode(rand::thread_rng().gen::<[u8; 32]>())
}

/// One-time pairing code without look-alike characters (~49 bits with 10 characters).
pub fn new_pairing_code() -> String {
    const A: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut r = rand::thread_rng();
    (0..10).map(|_| A[r.gen_range(0..A.len())] as char).collect()
}

pub fn normalize_code(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase()
}

/// Resolve a client-supplied relative path inside `root`.
///
/// Rejects absolute paths, `..`, Windows device/stream names, and any existing
/// symlink that leads outside `root`.
pub fn safe_join(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.replace('\\', "/");
    if rel.contains('\0') {
        bail!("invalid path");
    }
    let root = root.canonicalize().context("server folder missing")?;
    let mut out = root.clone();
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        check_component(part)?;
        out.push(part);
    }
    // Canonicalise the deepest existing ancestor so symlinks cannot escape.
    let mut probe = out.as_path();
    loop {
        match probe.symlink_metadata() {
            Ok(_) => {
                let real = probe.canonicalize().context("path is not accessible")?;
                if !real.starts_with(&root) {
                    bail!("path leaves the server folder");
                }
                break;
            }
            Err(_) => match probe.parent() {
                Some(p) => probe = p,
                None => bail!("invalid path"),
            },
        }
    }
    Ok(out)
}

fn check_component(part: &str) -> Result<()> {
    let mut comps = Path::new(part).components();
    let normal = matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None));
    let stem = part.split('.').next().unwrap_or("").to_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if !normal || part == ".." || device || part.contains(':') || part.ends_with(['.', ' ']) || part.chars().any(|c| c.is_control()) {
        bail!("path component '{}' is not allowed", part.escape_debug());
    }
    Ok(())
}

pub struct ExtractLimits {
    pub max_bytes: u64,
    pub max_files: usize,
}

impl Default for ExtractLimits {
    fn default() -> Self {
        Self { max_bytes: 40 << 30, max_files: 500_000 }
    }
}

/// Extract `archive` below `dest`. Every entry goes through [`safe_join`]; symlink
/// entries are refused and the real decompressed size is limited, not the declared one.
/// `strip` removes a leading folder; entries outside it are skipped.
pub fn extract_zip(archive: &Path, dest: &Path, strip: &str, limits: &ExtractLimits) -> Result<usize> {
    std::fs::create_dir_all(dest)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(archive)?)).context("not a valid ZIP archive")?;
    if zip.len() > limits.max_files {
        bail!("archive has too many files");
    }
    let mut left = limits.max_bytes;
    let mut n = 0;
    for i in 0..zip.len() {
        let mut e = zip.by_index(i)?;
        let name = e.name()?.replace('\\', "/");
        let Some(name) = name.strip_prefix(strip) else { continue };
        if name.is_empty() {
            continue;
        }
        if name.starts_with('/') {
            bail!("archive contains an absolute path");
        }
        if e.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            bail!("archive contains a symbolic link");
        }
        let out = safe_join(dest, name).with_context(|| format!("unsafe archive entry '{}'", name.escape_debug()))?;
        if e.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut f = std::io::BufWriter::new(std::fs::File::create(&out)?);
        let copied = std::io::copy(&mut (&mut e).take(left + 1), &mut f)?;
        if copied > left {
            bail!("archive expands beyond the allowed size");
        }
        left -= copied;
        f.flush()?;
        n += 1;
    }
    Ok(n)
}

/// Extra JVM arguments are an allow-list: tuning flags only. Anything that could load
/// code, run a program or change which jar starts is refused.
pub fn validate_jvm_args(args: &[String]) -> Result<()> {
    for a in args {
        let lower = a.to_lowercase();
        let tuning = lower.starts_with("-xx:") || lower.starts_with("-xss") || lower.starts_with("-xmn") || lower.starts_with("-d");
        let dangerous = ["onoutofmemoryerror", "onerror", "vmoptionsfile", "flags=", "java.class.path", "java.library.path",
            "java.system.class.loader", "java.security", "jdk.module", "java.ext", "java.endorsed", "sharedarchivefile", "sharedclasslistfile", "log4j", "logfile", "compilecommandfile", "compilerdirectivesfile", "startflightrecording", "jna.", "jmxremote", "heapdumppath", "errorfile"]
            .iter()
            .any(|d| lower.contains(d));
        if !tuning || dangerous || a.chars().any(|c| c.is_control() || c == '"') {
            bail!("JVM argument '{}' is not allowed", a.escape_debug());
        }
    }
    Ok(())
}

/// A console command is one line of text for Minecraft's stdin. It never reaches a shell.
pub fn sanitize_command(cmd: &str) -> Result<String> {
    let c = cmd.trim().trim_start_matches('/');
    if c.is_empty() {
        bail!("empty command");
    }
    if c.len() > 4096 || c.chars().any(|c| c.is_control()) {
        bail!("command contains line breaks or control characters");
    }
    Ok(c.to_string())
}

pub fn valid_player_name(n: &str) -> bool {
    (1..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Fixed-window limiter keyed by client.
pub struct RateLimiter {
    window: Duration,
    max: u32,
    hits: HashMap<String, (Instant, u32)>,
}

impl RateLimiter {
    pub fn new(max: u32, window: Duration) -> Self {
        Self { window, max, hits: HashMap::new() }
    }
    /// Record one hit; false means the client is over its limit.
    pub fn hit(&mut self, key: &str) -> bool {
        let now = Instant::now();
        if self.hits.len() > 10_000 {
            let w = self.window;
            self.hits.retain(|_, (t, _)| now - *t < w);
        }
        let e = self.hits.entry(key.into()).or_insert((now, 0));
        if now - e.0 >= self.window {
            *e = (now, 0);
        }
        e.1 = e.1.saturating_add(1);
        e.1 <= self.max
    }
    pub fn blocked(&self, key: &str) -> bool {
        self.hits.get(key).is_some_and(|(t, n)| t.elapsed() < self.window && *n >= self.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_is_rejected() {
        let d = tempfile::tempdir().unwrap();
        for bad in ["../x", "a/../../x", "..\\x", "C:\\x", "C:/x", "a/NUL", "con.txt", "a:b", "x\0", "a/b. "] {
            assert!(safe_join(d.path(), bad).is_err(), "{bad}");
        }
        assert!(safe_join(d.path(), "/a/b.txt").unwrap().ends_with("a/b.txt"));
        assert!(safe_join(d.path(), "").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_rejected() {
        let d = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc", d.path().join("l")).unwrap();
        assert!(safe_join(d.path(), "l/passwd").is_err());
    }

    #[test]
    fn zip_slip_and_bombs_are_rejected() {
        let d = tempfile::tempdir().unwrap();
        let make = |name: &str, len: usize| {
            let p = d.path().join("t.zip");
            let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&vec![0; len]).unwrap();
            z.finish().unwrap();
            p
        };
        let dest = d.path().join("out");
        assert!(extract_zip(&make("../evil", 1), &dest, "", &Default::default()).is_err());
        assert!(!d.path().join("evil").exists());
        let lim = ExtractLimits { max_bytes: 100, max_files: 10 };
        assert!(extract_zip(&make("big", 101), &dest, "", &lim).is_err());
        assert_eq!(extract_zip(&make("w/level.dat", 5), &dest, "w/", &lim).unwrap(), 1);
        assert!(dest.join("level.dat").exists());
    }

    #[test]
    fn jvm_args_and_commands() {
        let ok = |a: &str| validate_jvm_args(&[a.to_string()]).is_ok();
        assert!(ok("-XX:+UseG1GC") && ok("-Dfoo=bar") && ok("-Xss2M"));
        for bad in ["-javaagent:x.jar", "-XX:OnOutOfMemoryError=calc.exe", "-XX:OnError=x", "@args", "-cp", "-jar", "-agentlib:jdwp", "-Djava.library.path=x"] {
            assert!(!ok(bad), "{bad}");
        }
        assert_eq!(sanitize_command("/say hi").unwrap(), "say hi");
        assert!(sanitize_command("say hi\nop evil").is_err());
    }

    #[test]
    fn rate_limiter_blocks() {
        let mut r = RateLimiter::new(2, Duration::from_secs(60));
        assert!(r.hit("a") && r.hit("a") && !r.hit("a") && r.hit("b"));
        assert!(r.blocked("a") && !r.blocked("b"));
    }
}
