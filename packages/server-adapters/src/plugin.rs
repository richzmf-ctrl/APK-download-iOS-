//! Paper, Purpur and Spigot.
use crate::{installer::run_java, pick_loader, Ctx, Installed, LaunchTarget, LoaderVersion, Software, TTL};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use zmf_versions::{Hash, Progress};

const PAPER: &str = "https://fill.papermc.io/v3/projects/paper";
const PURPUR: &str = "https://api.purpurmc.org/v2/purpur";
const SPIGOT: &str = "https://hub.spigotmc.org";

#[derive(Deserialize)]
struct PaperProject {
    versions: HashMap<String, Vec<String>>,
}
#[derive(Deserialize)]
struct PaperBuild {
    id: u32,
    channel: String,
    downloads: HashMap<String, PaperDownload>,
}
#[derive(Deserialize)]
struct PaperDownload {
    name: String,
    url: String,
    checksums: HashMap<String, String>,
}
#[derive(Deserialize)]
struct PaperVersion {
    version: PaperVersionInfo,
}
#[derive(Deserialize)]
struct PaperVersionInfo {
    java: PaperJava,
}
#[derive(Deserialize)]
struct PaperJava {
    version: PaperJavaVersion,
}
#[derive(Deserialize)]
struct PaperJavaVersion {
    minimum: u32,
}

pub async fn paper_versions(ctx: &Ctx) -> Result<Vec<String>> {
    let p: PaperProject = ctx.versions.cached_json(PAPER, TTL).await?;
    Ok(p.versions.into_values().flatten().collect())
}

async fn builds(ctx: &Ctx, mc: &str) -> Result<Vec<PaperBuild>> {
    let mut b: Vec<PaperBuild> = ctx.versions.cached_json(&format!("{PAPER}/versions/{mc}/builds"), TTL).await?;
    b.sort_by_key(|b| std::cmp::Reverse(b.id));
    Ok(b)
}

pub async fn paper_builds(ctx: &Ctx, mc: &str) -> Result<Vec<LoaderVersion>> {
    Ok(builds(ctx, mc).await?.into_iter().map(|b| LoaderVersion { id: b.id.to_string(), stable: b.channel == "STABLE" || b.channel == "RECOMMENDED" }).collect())
}

pub async fn paper(ctx: &Ctx, mc: &str, build: Option<&str>, dir: &Path, progress: &Progress) -> Result<Installed> {
    let build = pick_loader(ctx, Software::Paper, mc, build).await?;
    let all = builds(ctx, mc).await?;
    let b = all.iter().find(|b| b.id.to_string() == build).context("Paper build disappeared")?;
    let d = b.downloads.get("server:default").context("Paper build has no server download")?;
    let sha = d.checksums.get("sha256").context("Paper published no checksum")?;
    ctx.versions.download(&d.url, &dir.join(&d.name), Some((Hash::Sha256, sha)), progress).await?;
    let info: PaperVersion = ctx.versions.cached_json(&format!("{PAPER}/versions/{mc}"), TTL).await?;
    // Never go below what Mojang requires for the same release.
    let java_major = info.version.java.version.minimum.max(ctx.versions.meta(mc).await?.java_major);
    Ok(Installed { launch: LaunchTarget::Jar(d.name.clone()), java_major, loader_version: Some(build), jvm_args: vec![] })
}

#[derive(Deserialize)]
struct PurpurProject {
    versions: Vec<String>,
}
#[derive(Deserialize)]
struct PurpurVersion {
    builds: PurpurBuilds,
}
#[derive(Deserialize)]
struct PurpurBuilds {
    all: Vec<String>,
}
#[derive(Deserialize)]
struct PurpurBuild {
    md5: String,
}

pub async fn purpur_versions(ctx: &Ctx) -> Result<Vec<String>> {
    Ok(ctx.versions.cached_json::<PurpurProject>(PURPUR, TTL).await?.versions)
}

pub async fn purpur_builds(ctx: &Ctx, mc: &str) -> Result<Vec<LoaderVersion>> {
    let v: PurpurVersion = ctx.versions.cached_json(&format!("{PURPUR}/{mc}"), TTL).await?;
    Ok(v.builds.all.into_iter().rev().map(|id| LoaderVersion { id, stable: true }).collect())
}

pub async fn purpur(ctx: &Ctx, mc: &str, build: Option<&str>, dir: &Path, progress: &Progress) -> Result<Installed> {
    let build = pick_loader(ctx, Software::Purpur, mc, build).await?;
    let b: PurpurBuild = ctx.versions.cached_json(&format!("{PURPUR}/{mc}/{build}"), TTL).await?;
    let name = format!("purpur-{mc}-{build}.jar");
    // MD5 is the only checksum Purpur's API provides.
    ctx.versions.download(&format!("{PURPUR}/{mc}/{build}/download"), &dir.join(&name), Some((Hash::Md5, &b.md5)), progress).await?;
    let java_major = ctx.versions.meta(mc).await?.java_major;
    Ok(Installed { launch: LaunchTarget::Jar(name), java_major, loader_version: Some(build), jvm_args: vec![] })
}

pub async fn spigot_versions(ctx: &Ctx) -> Result<Vec<String>> {
    let html = ctx.versions.cached_text(&format!("{SPIGOT}/versions/"), TTL).await?;
    let re = regex::Regex::new(r#"href="([0-9][0-9a-z.\-]*)\.json""#)?;
    Ok(re.captures_iter(&html).map(|c| c[1].to_string()).collect())
}

#[derive(Deserialize)]
struct SpigotMeta {
    #[serde(rename = "javaVersions")]
    java: Option<[u32; 2]>,
}

/// Spigot may not be redistributed, so it is compiled locally by the official BuildTools.
pub async fn spigot(ctx: &Ctx, mc: &str, dir: &Path, progress: &Progress) -> Result<Installed> {
    if !spigot_versions(ctx).await?.iter().any(|v| v == mc) {
        bail!("BuildTools does not support Minecraft {mc}");
    }
    let meta: SpigotMeta = ctx.versions.cached_json(&format!("{SPIGOT}/versions/{mc}.json"), TTL).await?;
    let mojang = ctx.versions.meta(mc).await?.java_major;
    // javaVersions are class-file versions: 52 = Java 8.
    let java_major = match meta.java {
        Some([min, max]) => mojang.clamp(min - 44, max - 44),
        None => mojang,
    };
    let java = ctx.java.ensure_jdk(java_major, progress).await?;
    let work = dir.join(".buildtools");
    tokio::fs::create_dir_all(&work).await?;
    let url = format!("{SPIGOT}/jenkins/job/BuildTools/lastSuccessfulBuild/artifact/target/BuildTools.jar");
    ctx.versions.download(&url, &work.join("BuildTools.jar"), None, progress).await?;
    progress("Compiling Spigot with BuildTools (this takes several minutes)", None);
    run_java(&java, &["-Xmx1536M", "-jar", "BuildTools.jar", "--rev", mc, "--output-dir", ".."], &work, progress).await?;
    let name = format!("spigot-{mc}.jar");
    if !dir.join(&name).is_file() {
        bail!("BuildTools finished without producing {name}");
    }
    tokio::fs::remove_dir_all(&work).await.ok();
    Ok(Installed { launch: LaunchTarget::Jar(name), java_major, loader_version: None, jvm_args: vec![] })
}
