//! Forge and NeoForge, which share an installer design but not a version scheme.
use crate::{installer::run_java, pick_loader, Ctx, Installed, LaunchTarget, LoaderVersion, Software, TTL};
use anyhow::{Context, Result};
use std::path::Path;
use zmf_versions::{cmp_versions, Hash, Progress};

#[derive(Clone, Copy, PartialEq)]
pub enum Family {
    Forge,
    Neo,
}

const FORGE: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEO: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
/// NeoForge's first releases (1.20.1) used Forge's coordinates and versioning.
const NEO_LEGACY: &str = "https://maven.neoforged.net/releases/net/neoforged/forge";

struct Entry {
    mc: String,
    version: String,
    base: &'static str,
}

fn parse_metadata(xml: &str) -> Vec<String> {
    xml.split("<version>").skip(1).filter_map(|s| s.split("</version>").next()).map(str::to_string).collect()
}

/// Map a NeoForge version to its Minecraft version: 20.4.x → 1.20.4, 21.0.x → 1.21, 26.1.2.x → 26.1.2.
pub(crate) fn neo_to_mc(v: &str) -> Option<String> {
    let mut p = v.split(['.', '-', '+']).map(|x| x.parse::<u32>().ok());
    let a = p.next()??;
    let b = p.next()??;
    let c = p.next()??;
    if a >= 26 {
        // Snapshot builds carry a '+' suffix and are not for a release.
        if v.contains('+') {
            return None;
        }
        return Some(if c == 0 { format!("{a}.{b}") } else { format!("{a}.{b}.{c}") });
    }
    if a < 20 {
        return None;
    }
    Some(if b == 0 { format!("1.{a}") } else { format!("1.{a}.{b}") })
}

async fn entries(ctx: &Ctx, f: Family) -> Result<Vec<Entry>> {
    let get = |base: &'static str| async move { Ok::<_, anyhow::Error>(parse_metadata(&ctx.versions.cached_text(&format!("{base}/maven-metadata.xml"), TTL).await?)) };
    let classic = |v: String, base| v.split_once('-').map(|(mc, _)| mc.to_string()).map(|mc| Entry { mc, version: v, base });
    let mut out: Vec<Entry> = match f {
        Family::Forge => get(FORGE).await?.into_iter().filter_map(|v| classic(v, FORGE)).collect(),
        Family::Neo => {
            let mut l: Vec<Entry> = get(NEO).await?.into_iter().filter_map(|v| neo_to_mc(&v).map(|mc| Entry { mc, version: v, base: NEO })).collect();
            if let Ok(old) = get(NEO_LEGACY).await {
                l.extend(old.into_iter().filter_map(|v| classic(v, NEO_LEGACY)));
            }
            l
        }
    };
    let key = |v: &str| v.split_once('-').filter(|(a, _)| a.starts_with("1.") && f == Family::Forge).map_or(v.to_string(), |x| x.1.to_string());
    out.sort_by(|a, b| cmp_versions(&key(&b.version), &key(&a.version)));
    Ok(out)
}

pub async fn versions(ctx: &Ctx, f: Family) -> Result<Vec<String>> {
    let mut v: Vec<String> = entries(ctx, f).await?.into_iter().map(|e| e.mc).collect();
    v.sort();
    v.dedup();
    Ok(v)
}

pub async fn loaders(ctx: &Ctx, f: Family, mc: &str) -> Result<Vec<LoaderVersion>> {
    Ok(entries(ctx, f)
        .await?
        .into_iter()
        .filter(|e| e.mc == mc)
        .map(|e| LoaderVersion { stable: !e.version.contains("beta") && !e.version.contains("alpha"), id: e.version })
        .collect())
}

pub async fn install(ctx: &Ctx, f: Family, mc: &str, loader: Option<&str>, dir: &Path, progress: &Progress) -> Result<Installed> {
    let sw = if f == Family::Forge { Software::Forge } else { Software::Neoforge };
    let version = pick_loader(ctx, sw, mc, loader).await?;
    let base = entries(ctx, f).await?.into_iter().find(|e| e.version == version).context("loader version disappeared")?.base;
    let artifact = base.rsplit('/').next().unwrap();
    let url = format!("{base}/{version}/{artifact}-{version}-installer.jar");
    let sha = ctx.versions.cached_text(&format!("{url}.sha1"), TTL).await?;
    let installer = "zmf-installer.jar";
    ctx.versions.download(&url, &dir.join(installer), Some((Hash::Sha1, &sha)), progress).await?;
    let java_major = ctx.versions.meta(mc).await?.java_major;
    let java = ctx.java.ensure(java_major, progress).await?;
    run_java(&java, &["-jar", installer, "--installServer"], dir, progress).await?;
    for f in [installer, "zmf-installer.jar.log", "installer.log"] {
        std::fs::remove_file(dir.join(f)).ok();
    }
    let launch = find_launch(dir, base, artifact, &version)?;
    Ok(Installed { launch, java_major, loader_version: Some(version), jvm_args: vec![] })
}

fn find_launch(dir: &Path, base: &str, artifact: &str, version: &str) -> Result<LaunchTarget> {
    let group = if base == FORGE { "net/minecraftforge" } else { "net/neoforged" };
    let args = format!("libraries/{group}/{artifact}/{version}/{}", if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" });
    if dir.join(&args).is_file() {
        return Ok(LaunchTarget::ArgsFile(args));
    }
    // Before 1.17 the installer leaves a launchable jar next to the vanilla one.
    std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(&format!("{artifact}-{version}")) && n.ends_with(".jar") && !n.contains("installer"))
        .min_by_key(|n| n.len())
        .map(LaunchTarget::Jar)
        .context("the installer did not produce a launchable server")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neo_mapping() {
        for (v, mc) in [("20.2.88", "1.20.2"), ("21.0.167", "1.21"), ("21.1.200", "1.21.1"), ("21.11.5-beta", "1.21.11"), ("26.1.0.5-beta", "26.1"), ("26.1.2.7", "26.1.2")] {
            assert_eq!(neo_to_mc(v).as_deref(), Some(mc), "{v}");
        }
        assert_eq!(neo_to_mc("26.1.0.0-alpha.1+snapshot-1"), None);
        assert_eq!(neo_to_mc("0.25w14craftmine.3-beta"), None);
    }
    #[test]
    fn metadata() {
        assert_eq!(parse_metadata("<versions><version>a</version>\n<version>b</version></versions>"), ["a", "b"]);
    }
}
