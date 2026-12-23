use super::*;
use axum::body::Body;
use axum::extract::{Path, Query};
use serde::Deserialize;
use zmf_content::{accepted_loaders, modpack, Installed};
use zmf_protocol::{CreateServer, Resources, Software};
use zmf_security::safe_join;

#[derive(Deserialize)]
pub struct SearchQ {
    provider: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    kind: String,
    server: Option<String>,
    category: Option<String>,
    #[serde(default)]
    offset: usize,
}
pub async fn search(State(api): S, _a: Auth, Query(q): Query<SearchQ>) -> Res {
    let c = q.server.as_deref().map(|s| api.app.server(s).map(|s| s.cfg())).transpose()?;
    let loaders = c.as_ref().map_or(&[][..], |c| accepted_loaders(c.software.id()));
    let kind = match &c {
        Some(c) if c.software.content_dir() == Some("plugins") => "plugin",
        Some(_) => "mod",
        None if q.kind == "modpack" => "modpack",
        None => "mod",
    };
    if c.is_some() && loaders.is_empty() {
        return Err(anyhow::anyhow!("this server type does not load mods or plugins").into());
    }
    let hits = api.app.content().search(&zmf_content::Query { provider: &q.provider, text: &q.q, kind, mc: c.as_ref().map(|c| c.mc_version.as_str()), loaders, category: q.category.as_deref().filter(|c| !c.is_empty()), offset: q.offset }).await?;
    Ok(Json(json!(hits)))
}
#[derive(Deserialize)]
pub struct ReleaseQ {
    provider: String,
    project: String,
    server: Option<String>,
}
pub async fn releases(State(api): S, _a: Auth, Query(q): Query<ReleaseQ>) -> Res {
    let c = q.server.as_deref().map(|s| api.app.server(s).map(|s| s.cfg())).transpose()?;
    let l = c.as_ref().map_or(&[][..], |c| accepted_loaders(c.software.id()));
    Ok(Json(json!(api.app.content().releases(&q.provider, &q.project, c.as_ref().map(|c| c.mc_version.as_str()), l).await?)))
}

#[derive(Deserialize)]
pub struct Install {
    provider: String,
    project: String,
    release: Option<String>,
}
pub async fn install(State(api): S, a: Auth, Path(id): Path<String>, Json(i): Json<Install>) -> Res {
    a.need(Role::Admin)?;
    let s = api.app.server(&id)?;
    let r = api.app.install_content(&s, &i.provider, &i.project, i.release.as_deref()).await?;
    Ok(Json(json!(r)))
}
pub async fn installed(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Moderator)?;
    let s = api.app.server(&id)?;
    if s.cfg().software.content_dir().is_none() {
        return Ok(Json(json!([])));
    }
    let known: Vec<Installed> = api.app.db.get("content", &id).unwrap_or_default();
    let mut v: Vec<Value> = std::fs::read_dir(api.app.content_dir(&s)?)?
        .flatten()
        .filter_map(|e| {
            let f = e.file_name().to_string_lossy().into_owned();
            let base = f.strip_suffix(".disabled").unwrap_or(&f);
            if !base.ends_with(".jar") {
                return None;
            }
            let k = known.iter().find(|k| k.file_name == base);
            Some(json!({"file": f, "enabled": base == f, "size": e.metadata().ok()?.len(), "title": k.map_or(base, |k| &k.title), "release": k.map(|k| &k.release_name), "provider": k.map(|k| &k.provider), "project": k.map(|k| &k.project)}))
        })
        .collect();
    v.sort_by_key(|e| e["title"].as_str().unwrap_or("").to_lowercase());
    Ok(Json(json!(v)))
}
pub async fn updates(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Moderator)?;
    let c = api.app.server(&id)?.cfg();
    let known: Vec<Installed> = api.app.db.get("content", &id).unwrap_or_default();
    let content = api.app.content();
    let mut out = vec![];
    for k in known {
        let Ok(r) = content.releases(&k.provider, &k.project, Some(&c.mc_version), accepted_loaders(c.software.id())).await else { continue };
        if let Some(n) = r.iter().find(|r| r.channel.eq_ignore_ascii_case("release")).filter(|n| n.id != k.release) {
            out.push(json!({"provider": k.provider, "project": k.project, "title": k.title, "current": k.release_name, "release": n.id, "latest": n.name}));
        }
    }
    Ok(Json(json!(out)))
}
#[derive(Deserialize)]
pub struct FileQ {
    file: String,
    #[serde(default)]
    enabled: bool,
}
fn content_file(api: &Api, a: &Auth, id: &str, file: &str) -> Result<std::path::PathBuf, Error> {
    a.need(Role::Admin)?;
    let s = api.app.server(id)?;
    if s.state().active() {
        return Err(anyhow::anyhow!("stop the server first").into());
    }
    if file.contains(['/', '\\']) || !file.trim_end_matches(".disabled").ends_with(".jar") {
        return Err(anyhow::anyhow!("invalid file name").into());
    }
    Ok(safe_join(&api.app.content_dir(&s)?, file)?)
}
pub async fn toggle(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<FileQ>) -> Res {
    let p = content_file(&api, &a, &id, &q.file)?;
    let base = q.file.trim_end_matches(".disabled");
    let to = p.with_file_name(if q.enabled { base.to_string() } else { format!("{base}.disabled") });
    if to != p {
        std::fs::rename(p, to)?;
    }
    ok()
}
pub async fn uninstall(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<FileQ>) -> Res {
    std::fs::remove_file(content_file(&api, &a, &id, &q.file)?)?;
    let mut known: Vec<Installed> = api.app.db.get("content", &id).unwrap_or_default();
    known.retain(|k| k.file_name != q.file.trim_end_matches(".disabled"));
    api.app.db.put("content", &id, &known)?;
    ok()
}

#[derive(Deserialize)]
pub struct PackQ {
    #[serde(default)]
    accept_eula: bool,
    max_heap_mb: Option<u32>,
    name: Option<String>,
}
async fn create_from(api: &Api, t: tempfile::TempPath, q: PackQ) -> Res {
    let i = modpack::inspect(&t)?;
    let r = CreateServer {
        name: q.name.filter(|n| !n.is_empty()).unwrap_or_else(|| i.name.chars().take(60).collect()), description: format!("Modpack: {}", i.name), category: String::new(), public: false,
        software: serde_json::from_value::<Software>(json!(i.software))?, mc_version: i.mc_version, loader_version: i.loader_version, port: 0,
        resources: Resources { max_heap_mb: q.max_heap_mb.unwrap_or(4096), ..Default::default() }, accept_eula: q.accept_eula, properties: Default::default(), gamerules: Default::default(), world_border: None,
        public_address: String::new(), start_after_install: false, custom_jar: None, custom_java: None,
    };
    // The installer task deletes the file when it is done.
    let p = t.keep()?;
    let s = match api.app.create(r, Some(p.clone())).await {
        Ok(s) => s,
        Err(e) => {
            std::fs::remove_file(p).ok();
            return Err(e.into());
        }
    };
    Ok(Json(api.app.view(&s)))
}
pub async fn import_pack(State(api): S, a: Auth, Query(q): Query<PackQ>, body: Body) -> Res {
    a.need(Role::Admin)?;
    let t = files::receive(&api, body).await?;
    create_from(&api, t, q).await
}
#[derive(Deserialize)]
pub struct RemotePack {
    project: String,
    release: String,
    #[serde(flatten)]
    q: PackQ,
}
pub async fn remote_pack(State(api): S, a: Auth, Json(r): Json<RemotePack>) -> Res {
    a.need(Role::Admin)?;
    let all = api.app.content().releases("modrinth", &r.project, None, &[]).await?;
    let x = all.into_iter().find(|x| x.id == r.release).ok_or(anyhow::anyhow!("release not found"))?;
    let t = tempfile::NamedTempFile::new_in(api.app.data.join("tmp"))?.into_temp_path();
    let (k, h) = x.hash.as_ref().ok_or(anyhow::anyhow!("this release has no checksum"))?;
    let none: zmf_versions::Progress = Arc::new(|_, _| {});
    api.app.ctx.versions.download(x.url.as_deref().unwrap_or(""), &t, Some((*k, h)), &none).await?;
    create_from(&api, t, r.q).await
}
