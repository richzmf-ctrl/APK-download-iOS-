//! Vanilla, Fabric and Quilt.
use crate::{installer::run_java, pick_loader, Ctx, Installed, LaunchTarget, LoaderVersion, Software, TTL};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::Path;
use zmf_versions::{at_least, cmp_versions, Hash, Progress};

const LOG4J_FIX: &str = "log4j2_112-116.xml";
const LOG4J_FIX_SHA1: &str = "02937d122c86ce73319ef9975b58896fc1b491d1";

pub async fn vanilla(ctx: &Ctx, mc: &str, dir: &Path, progress: &Progress) -> Result<Installed> {
    let meta = ctx.versions.meta(mc).await?;
    let jar = meta.server.with_context(|| format!("Mojang publishes no dedicated server for {mc}"))?;
    let name = format!("minecraft_server.{mc}.jar");
    ctx.versions.download(&jar.url, &dir.join(&name), Some((Hash::Sha1, &jar.sha1)), progress).await?;
    let mut jvm_args = vec![];
    if at_least(mc, "1.12") && cmp_versions(mc, "1.17").is_lt() {
        let url = format!("https://launcher.mojang.com/v1/objects/{LOG4J_FIX_SHA1}/{LOG4J_FIX}");
        ctx.versions.download(&url, &dir.join(LOG4J_FIX), Some((Hash::Sha1, LOG4J_FIX_SHA1)), progress).await?;
        jvm_args.push(format!("-Dlog4j.configurationFile={LOG4J_FIX}"));
    }
    Ok(Installed { launch: LaunchTarget::Jar(name), java_major: meta.java_major, loader_version: None, jvm_args })
}

#[derive(Deserialize)]
struct Ver {
    version: String,
    #[serde(default)]
    stable: bool,
    #[serde(default)]
    url: String,
}
#[derive(Deserialize)]
struct LoaderEntry {
    loader: Ver,
}

async fn games(ctx: &Ctx, base: &str) -> Result<Vec<String>> {
    let v: Vec<Ver> = ctx.versions.cached_json(&format!("{base}/versions/game"), TTL).await?;
    Ok(v.into_iter().map(|v| v.version).collect())
}

async fn loaders(ctx: &Ctx, base: &str, mc: &str) -> Result<Vec<LoaderVersion>> {
    let v: Vec<LoaderEntry> = ctx.versions.cached_json(&format!("{base}/versions/loader/{mc}"), TTL).await?;
    Ok(v.into_iter()
        // Quilt has no "stable" field; its pre-releases carry a suffix.
        .map(|l| LoaderVersion { stable: l.loader.stable || (base == QUILT && !l.loader.version.contains('-')), id: l.loader.version })
        .collect())
}

const FABRIC: &str = "https://meta.fabricmc.net/v2";
const QUILT: &str = "https://meta.quiltmc.org/v3";

pub async fn fabric_versions(ctx: &Ctx) -> Result<Vec<String>> {
    games(ctx, FABRIC).await
}
pub async fn fabric_loaders(ctx: &Ctx, mc: &str) -> Result<Vec<LoaderVersion>> {
    loaders(ctx, FABRIC, mc).await
}
pub async fn quilt_versions(ctx: &Ctx) -> Result<Vec<String>> {
    games(ctx, QUILT).await
}
pub async fn quilt_loaders(ctx: &Ctx, mc: &str) -> Result<Vec<LoaderVersion>> {
    loaders(ctx, QUILT, mc).await
}

pub async fn fabric(ctx: &Ctx, mc: &str, loader: Option<&str>, dir: &Path, progress: &Progress) -> Result<Installed> {
    let loader = pick_loader(ctx, Software::Fabric, mc, loader).await?;
    let inst: Vec<Ver> = ctx.versions.cached_json(&format!("{FABRIC}/versions/installer"), TTL).await?;
    let inst = inst.iter().find(|i| i.stable).or(inst.first()).context("no Fabric installer published")?;
    let name = "fabric-server-launch.jar".to_string();
    // Generated per request by Fabric, which publishes no checksum for it.
    let url = format!("{FABRIC}/versions/loader/{mc}/{loader}/{}/server/jar", inst.version);
    ctx.versions.download(&url, &dir.join(&name), None, progress).await?;
    let java_major = ctx.versions.meta(mc).await?.java_major;
    Ok(Installed { launch: LaunchTarget::Jar(name), java_major, loader_version: Some(loader), jvm_args: vec![] })
}

pub async fn quilt(ctx: &Ctx, mc: &str, loader: Option<&str>, dir: &Path, progress: &Progress) -> Result<Installed> {
    let loader = pick_loader(ctx, Software::Quilt, mc, loader).await?;
    let inst: Vec<Ver> = ctx.versions.cached_json(&format!("{QUILT}/versions/installer"), TTL).await?;
    let inst = inst.first().context("no Quilt installer published")?;
    let sha = ctx.versions.cached_text(&format!("{}.sha1", inst.url), TTL).await?;
    let jar = dir.join("quilt-installer.jar");
    ctx.versions.download(&inst.url, &jar, Some((Hash::Sha1, &sha)), progress).await?;
    let java_major = ctx.versions.meta(mc).await?.java_major;
    // The installer itself needs Java 17+, independent of the game's runtime.
    let java = ctx.java.ensure(java_major.max(17), progress).await?;
    run_java(&java, &["-jar", "quilt-installer.jar", "install", "server", mc, &loader, "--install-dir=.", "--download-server"], dir, progress).await?;
    std::fs::remove_file(&jar).ok();
    Ok(Installed { launch: LaunchTarget::Jar("quilt-server-launch.jar".into()), java_major, loader_version: Some(loader), jvm_args: vec![] })
}
