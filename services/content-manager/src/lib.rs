//! ZMF Content Center V1 — Modrinth, Hangar and CurseForge behind one interface.
pub mod modpack;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use zmf_versions::{Hash, Progress, Versions};

const MODRINTH: &str = "https://api.modrinth.com/v2";
const HANGAR: &str = "https://hangar.papermc.io/api/v1";
const CURSE: &str = "https://api.curseforge.com/v1";

#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    pub provider: String,
    pub id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon: Option<String>,
    pub downloads: u64,
    pub categories: Vec<String>,
    /// "required", "optional", "unsupported" or "unknown".
    pub client_side: String,
    pub server_side: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Release {
    pub id: String,
    pub name: String,
    pub channel: String,
    pub date: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub file_name: String,
    /// None when the author does not allow third-party downloads.
    pub url: Option<String>,
    #[serde(skip)]
    pub hash: Option<(Hash, String)>,
    /// (project, exact version) pairs that must be installed too.
    pub requires: Vec<(String, Option<String>)>,
}

/// One installed file, kept by the engine per server.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Installed {
    pub provider: String,
    pub project: String,
    pub title: String,
    pub release: String,
    pub release_name: String,
    pub file_name: String,
}

#[derive(Clone)]
pub struct Content {
    pub net: Versions,
    pub curseforge_key: Option<String>,
}

pub struct Query<'a> {
    pub provider: &'a str,
    pub text: &'a str,
    /// mod, plugin or modpack
    pub kind: &'a str,
    pub mc: Option<&'a str>,
    /// Loader ids that the target accepts, e.g. paper → paper, spigot, bukkit.
    pub loaders: &'a [&'a str],
    pub category: Option<&'a str>,
    pub offset: usize,
}

/// Loader ids a platform can run.
pub fn accepted_loaders(software: &str) -> &'static [&'static str] {
    match software {
        "paper" => &["paper", "spigot", "bukkit"],
        "purpur" => &["purpur", "paper", "spigot", "bukkit"],
        "spigot" => &["spigot", "bukkit"],
        "fabric" => &["fabric"],
        "quilt" => &["quilt", "fabric"],
        "forge" => &["forge"],
        "neoforge" => &["neoforge"],
        _ => &[],
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}
fn list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}
/// Ids end up in URLs, so only plain identifiers are accepted.
fn check_id(id: &str) -> Result<&str> {
    if id.is_empty() || id.len() > 100 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b)) || id.starts_with('.') {
        bail!("invalid project id");
    }
    Ok(id)
}

impl Content {
    async fn get(&self, url: &str, q: &[(&str, String)]) -> Result<Value> {
        let mut r = self.net.http.get(url).query(q);
        if url.starts_with(CURSE) {
            let key = self.curseforge_key.as_deref().context("CurseForge needs your own API key. Add it in Engine Settings")?;
            r = r.header("x-api-key", key);
        }
        Ok(r.send().await?.error_for_status()?.json().await?)
    }

    pub async fn search(&self, q: &Query<'_>) -> Result<Vec<Hit>> {
        match q.provider {
            "modrinth" => {
                let mut facets = vec![vec![format!("project_type:{}", q.kind)]];
                if let Some(v) = q.mc {
                    facets.push(vec![format!("versions:{v}")]);
                }
                if !q.loaders.is_empty() {
                    facets.push(q.loaders.iter().map(|l| format!("categories:{l}")).collect());
                }
                if let Some(c) = q.category {
                    facets.push(vec![format!("categories:{c}")]);
                }
                if q.kind != "modpack" {
                    facets.push(vec!["server_side:required".into(), "server_side:optional".into(), "server_side:unknown".into()]);
                }
                let v = self.get(&format!("{MODRINTH}/search"), &[("query", q.text.into()), ("facets", serde_json::to_string(&facets)?), ("offset", q.offset.to_string()), ("limit", "20".into())]).await?;
                Ok(v["hits"].as_array().context("unexpected response")?.iter().map(|h| Hit {
                    provider: "modrinth".into(), id: s(&h["project_id"]), title: s(&h["title"]), description: s(&h["description"]), author: s(&h["author"]),
                    icon: h["icon_url"].as_str().filter(|u| !u.is_empty()).map(String::from), downloads: h["downloads"].as_u64().unwrap_or(0), categories: list(&h["display_categories"]),
                    client_side: s(&h["client_side"]), server_side: s(&h["server_side"]),
                }).collect())
            }
            "hangar" => {
                if q.kind != "plugin" {
                    bail!("Hangar only hosts plugins");
                }
                let mut p = vec![("query", q.text.to_string()), ("limit", "20".into()), ("offset", q.offset.to_string()), ("platform", "PAPER".into())];
                if let Some(v) = q.mc {
                    p.push(("version", v.into()));
                }
                if let Some(c) = q.category {
                    p.push(("category", c.into()));
                }
                let v = self.get(&format!("{HANGAR}/projects"), &p).await?;
                Ok(v["result"].as_array().context("unexpected response")?.iter().map(|h| Hit {
                    provider: "hangar".into(), id: s(&h["namespace"]["slug"]), title: s(&h["name"]), description: s(&h["description"]), author: s(&h["namespace"]["owner"]),
                    icon: h["avatarUrl"].as_str().map(String::from), downloads: h["stats"]["downloads"].as_u64().unwrap_or(0), categories: vec![s(&h["category"])],
                    client_side: "unsupported".into(), server_side: "required".into(),
                }).collect())
            }
            "curseforge" => {
                let class = match q.kind { "plugin" => "5", "modpack" => "4471", _ => "6" };
                let mut p = vec![("gameId", "432".to_string()), ("classId", class.into()), ("searchFilter", q.text.into()), ("index", q.offset.to_string()), ("pageSize", "20".into()), ("sortField", "2".into()), ("sortOrder", "desc".into())];
                if let Some(v) = q.mc {
                    p.push(("gameVersion", v.into()));
                }
                if let Some(l) = q.loaders.first().and_then(|l| curse_loader(l)) {
                    p.push(("modLoaderType", l.to_string()));
                }
                let v = self.get(&format!("{CURSE}/mods/search"), &p).await?;
                Ok(v["data"].as_array().context("unexpected response")?.iter().map(|h| Hit {
                    provider: "curseforge".into(), id: h["id"].to_string(), title: s(&h["name"]), description: s(&h["summary"]), author: s(&h["authors"][0]["name"]),
                    icon: h["logo"]["thumbnailUrl"].as_str().map(String::from), downloads: h["downloadCount"].as_f64().unwrap_or(0.0) as u64,
                    categories: h["categories"].as_array().into_iter().flatten().map(|c| s(&c["name"])).collect(), client_side: "unknown".into(), server_side: "unknown".into(),
                }).collect())
            }
            p => bail!("unknown content provider '{p}'"),
        }
    }

    pub async fn title(&self, provider: &str, project: &str) -> Result<String> {
        let id = check_id(project)?;
        Ok(match provider {
            "modrinth" => s(&self.get(&format!("{MODRINTH}/project/{id}"), &[]).await?["title"]),
            "hangar" => s(&self.get(&format!("{HANGAR}/projects/{id}"), &[]).await?["name"]),
            _ => s(&self.get(&format!("{CURSE}/mods/{id}"), &[]).await?["data"]["name"]),
        })
    }

    /// Releases compatible with a Minecraft version and loader set, newest first.
    pub async fn releases(&self, provider: &str, project: &str, mc: Option<&str>, loaders: &[&str]) -> Result<Vec<Release>> {
        let id = check_id(project)?;
        match provider {
            "modrinth" => {
                let mut p = vec![];
                if let Some(v) = mc {
                    p.push(("game_versions", json!([v]).to_string()));
                }
                if !loaders.is_empty() {
                    p.push(("loaders", json!(loaders).to_string()));
                }
                let v = self.get(&format!("{MODRINTH}/project/{id}/version"), &p).await?;
                Ok(v.as_array().context("unexpected response")?.iter().filter_map(modrinth_release).collect())
            }
            "hangar" => {
                let mut p = vec![("platform", "PAPER".to_string()), ("limit", "25".into())];
                if let Some(v) = mc {
                    p.push(("platformVersion", v.into()));
                }
                let v = self.get(&format!("{HANGAR}/projects/{id}/versions"), &p).await?;
                Ok(v["result"].as_array().context("unexpected response")?.iter().map(|r| {
                    let d = &r["downloads"]["PAPER"];
                    let deps = r["pluginDependencies"]["PAPER"].as_array().into_iter().flatten();
                    Release {
                        id: s(&r["name"]), name: s(&r["name"]), channel: s(&r["channel"]["name"]), date: s(&r["createdAt"]), game_versions: list(&r["platformDependencies"]["PAPER"]), loaders: vec!["paper".into()],
                        // Externally hosted plugins have no file to verify.
                        file_name: d["fileInfo"]["name"].as_str().unwrap_or("external").into(),
                        url: d["downloadUrl"].as_str().filter(|_| d["fileInfo"].is_object()).map(String::from),
                        hash: d["fileInfo"]["sha256Hash"].as_str().map(|h| (Hash::Sha256, h.into())),
                        requires: deps.filter(|d| d["required"] == true && d["externalUrl"].is_null()).map(|d| (s(&d["name"]), None)).collect(),
                    }
                }).collect())
            }
            "curseforge" => {
                let mut p = vec![("pageSize", "30".to_string())];
                if let Some(v) = mc {
                    p.push(("gameVersion", v.into()));
                }
                if let Some(l) = loaders.first().and_then(|l| curse_loader(l)) {
                    p.push(("modLoaderType", l.to_string()));
                }
                let v = self.get(&format!("{CURSE}/mods/{id}/files"), &p).await?;
                Ok(v["data"].as_array().context("unexpected response")?.iter().map(|f| Release {
                    id: f["id"].to_string(), name: s(&f["displayName"]), channel: match f["releaseType"].as_u64() { Some(1) => "release", Some(2) => "beta", _ => "alpha" }.into(), date: s(&f["fileDate"]),
                    game_versions: list(&f["gameVersions"]), loaders: vec![], file_name: s(&f["fileName"]), url: f["downloadUrl"].as_str().map(String::from),
                    hash: f["hashes"].as_array().into_iter().flatten().find(|h| h["algo"] == 1).map(|h| (Hash::Sha1, s(&h["value"]))),
                    requires: f["dependencies"].as_array().into_iter().flatten().filter(|d| d["relationType"] == 3).map(|d| (d["modId"].to_string(), None)).collect(),
                }).collect())
            }
            p => bail!("unknown content provider '{p}'"),
        }
    }

    /// Install a project and its required dependencies into `dir`. `have` lists projects already there.
    #[allow(clippy::too_many_arguments)]
    pub async fn install(&self, provider: &str, project: &str, release: Option<&str>, mc: &str, loaders: &[&str], dir: &Path, have: &[Installed], progress: &Progress) -> Result<Vec<Installed>> {
        let mut todo = vec![(project.to_string(), release.map(String::from))];
        let mut seen: HashSet<String> = have.iter().filter(|h| h.provider == provider && h.project != project).map(|h| h.project.clone()).collect();
        // Resolve the whole set first, so a missing dependency changes nothing on disk.
        let mut plan = vec![];
        while let Some((p, want)) = todo.pop() {
            if !seen.insert(p.clone()) {
                continue;
            }
            if plan.len() > 60 {
                bail!("too many dependencies");
            }
            let all = self.releases(provider, &p, Some(mc), loaders).await?;
            let title = self.title(provider, &p).await?;
            let pick = match &want {
                Some(w) => all.iter().find(|r| r.id == *w),
                None => all.iter().find(|r| r.channel.eq_ignore_ascii_case("release")).or(all.first()),
            };
            let r = pick.with_context(|| format!("{title} has no matching release for Minecraft {mc} on {}", loaders.join("/")))?.clone();
            if r.url.is_none() {
                bail!("the author of {title} does not allow downloads outside the original site. Download it there and upload the file");
            }
            todo.extend(r.requires.clone());
            plan.push((p, title, r));
        }
        let mut done = vec![];
        for (p, title, r) in plan {
            let file = r.file_name.clone();
            if !file.to_lowercase().ends_with(".jar") {
                bail!("{title} is not a JAR file");
            }
            let dest = zmf_security::safe_join(dir, &file)?;
            if dest.parent() != Some(dir.canonicalize()?.as_path()) {
                bail!("unsafe file name");
            }
            let hash = r.hash.as_ref().map(|(k, h)| (*k, h.as_str()));
            self.net.download(r.url.as_deref().unwrap(), &dest, hash, progress).await?;
            done.push(Installed { provider: provider.into(), project: p, title, release: r.id, release_name: r.name, file_name: file });
        }
        Ok(done)
    }
}

fn curse_loader(l: &str) -> Option<u8> {
    Some(match l {
        "forge" => 1,
        "fabric" => 4,
        "quilt" => 5,
        "neoforge" => 6,
        _ => return None,
    })
}

fn modrinth_release(v: &Value) -> Option<Release> {
    let files = v["files"].as_array()?;
    let f = files.iter().find(|f| f["primary"] == true).or(files.first())?;
    Some(Release {
        id: s(&v["id"]), name: s(&v["version_number"]), channel: s(&v["version_type"]), date: s(&v["date_published"]), game_versions: list(&v["game_versions"]), loaders: list(&v["loaders"]),
        file_name: s(&f["filename"]), url: f["url"].as_str().map(String::from), hash: f["hashes"]["sha512"].as_str().map(|h| (Hash::Sha512, h.into())),
        requires: v["dependencies"].as_array().into_iter().flatten().filter(|d| d["dependency_type"] == "required").filter_map(|d| Some((d["project_id"].as_str()?.to_string(), d["version_id"].as_str().map(String::from)))).collect(),
    })
}
