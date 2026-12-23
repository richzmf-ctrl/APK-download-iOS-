//! ZMF ServerDNA V1 — one installation adapter per server platform.
//!
//! Every adapter answers from the platform's own metadata, so a loader/Minecraft
//! combination is only offered when the platform really publishes it.
mod forge;
mod installer;
mod plugin;
mod simple;

use anyhow::{bail, Result};
use serde::Serialize;
use std::path::Path;
use std::time::Duration;
pub use zmf_protocol::{LaunchTarget, Software};
use zmf_versions::{at_least, cmp_versions, JavaManager, Progress, Versions};

pub(crate) const TTL: Duration = Duration::from_secs(1800);

#[derive(Clone)]
pub struct Ctx {
    pub versions: Versions,
    pub java: JavaManager,
}

#[derive(Clone, Debug, Serialize)]
pub struct GameVersion {
    pub id: String,
    pub kind: String,
    pub released: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct LoaderVersion {
    pub id: String,
    pub stable: bool,
}

#[derive(Clone, Debug)]
pub struct Installed {
    pub launch: LaunchTarget,
    pub java_major: u32,
    pub loader_version: Option<String>,
    pub jvm_args: Vec<String>,
}

/// Minecraft versions this platform publishes, newest first.
pub async fn game_versions(ctx: &Ctx, sw: Software, snapshots: bool) -> Result<Vec<GameVersion>> {
    let official = ctx.versions.list(snapshots).await?;
    let supported: Option<Vec<String>> = match sw {
        Software::Vanilla | Software::Custom => None,
        Software::Paper => Some(plugin::paper_versions(ctx).await?),
        Software::Purpur => Some(plugin::purpur_versions(ctx).await?),
        Software::Spigot => Some(plugin::spigot_versions(ctx).await?),
        Software::Fabric => Some(simple::fabric_versions(ctx).await?),
        Software::Quilt => Some(simple::quilt_versions(ctx).await?),
        Software::Forge => Some(forge::versions(ctx, forge::Family::Forge).await?),
        Software::Neoforge => Some(forge::versions(ctx, forge::Family::Neo).await?),
    };
    Ok(official
        .into_iter()
        .filter(|v| supported.as_ref().is_none_or(|s| s.contains(&v.id)))
        .map(|v| GameVersion { id: v.id, kind: v.kind, released: v.release_time })
        .collect())
}

/// Loader or build numbers for one Minecraft version, newest first.
pub async fn loader_versions(ctx: &Ctx, sw: Software, mc: &str) -> Result<Vec<LoaderVersion>> {
    match sw {
        Software::Vanilla | Software::Custom | Software::Spigot => Ok(vec![]),
        Software::Paper => plugin::paper_builds(ctx, mc).await,
        Software::Purpur => plugin::purpur_builds(ctx, mc).await,
        Software::Fabric => simple::fabric_loaders(ctx, mc).await,
        Software::Quilt => simple::quilt_loaders(ctx, mc).await,
        Software::Forge => forge::loaders(ctx, forge::Family::Forge, mc).await,
        Software::Neoforge => forge::loaders(ctx, forge::Family::Neo, mc).await,
    }
}

pub(crate) async fn pick_loader(ctx: &Ctx, sw: Software, mc: &str, want: Option<&str>) -> Result<String> {
    let all = loader_versions(ctx, sw, mc).await?;
    let found = match want.filter(|w| !w.is_empty()) {
        Some(w) => all.iter().find(|l| l.id == w),
        None => all.iter().find(|l| l.stable).or(all.first()),
    };
    match found {
        Some(l) => Ok(l.id.clone()),
        None => bail!("{} does not publish {} for Minecraft {mc}", sw.id(), want.unwrap_or("a build")),
    }
}

/// Install server files into `dir` and report how to launch them.
pub async fn install(ctx: &Ctx, sw: Software, mc: &str, loader: Option<&str>, dir: &Path, progress: &Progress) -> Result<Installed> {
    tokio::fs::create_dir_all(dir).await?;
    let mut out = match sw {
        Software::Vanilla => simple::vanilla(ctx, mc, dir, progress).await?,
        Software::Fabric => simple::fabric(ctx, mc, loader, dir, progress).await?,
        Software::Quilt => simple::quilt(ctx, mc, loader, dir, progress).await?,
        Software::Paper => plugin::paper(ctx, mc, loader, dir, progress).await?,
        Software::Purpur => plugin::purpur(ctx, mc, loader, dir, progress).await?,
        Software::Spigot => plugin::spigot(ctx, mc, dir, progress).await?,
        Software::Forge => forge::install(ctx, forge::Family::Forge, mc, loader, dir, progress).await?,
        Software::Neoforge => forge::install(ctx, forge::Family::Neo, mc, loader, dir, progress).await?,
        Software::Custom => bail!("custom servers are launched from files you provide"),
    };
    // Log4Shell (CVE-2021-44228): the affected releases are still installable, so apply
    // Mojang's published mitigation to every one of them.
    if at_least(mc, "1.17") && cmp_versions(mc, "1.18.1").is_lt() {
        out.jvm_args.push("-Dlog4j2.formatMsgNoLookups=true".into());
    }
    Ok(out)
}
