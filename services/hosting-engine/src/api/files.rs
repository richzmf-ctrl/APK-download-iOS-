use super::*;
use axum::body::Body;
use axum::extract::{Path, Query};
use futures_util::StreamExt;
use serde::Deserialize;
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use zmf_security::safe_join;

#[derive(Deserialize)]
pub struct P {
    #[serde(default)]
    path: String,
}

fn at(api: &Api, a: &Auth, id: &str, path: &str) -> Result<(Arc<crate::server::Server>, PathBuf), Error> {
    // File access can place executable code, so it needs the same role as running commands.
    a.need(Role::Admin)?;
    let s = api.app.server(id)?;
    let p = safe_join(&s.dir(), path)?;
    Ok((s, p))
}
fn is_root(s: &crate::server::Server, p: &std::path::Path) -> bool {
    s.dir().canonicalize().is_ok_and(|d| d == p)
}

pub async fn list(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<P>) -> Res {
    let (_, p) = at(&api, &a, &id, &q.path)?;
    let mut v: Vec<Value> = std::fs::read_dir(&p)
        .map_err(|_| anyhow::anyhow!("folder not found"))?
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            Some(json!({"name": e.file_name().to_string_lossy(), "dir": m.is_dir(), "size": m.len(), "modified": t}))
        })
        .collect();
    v.sort_by_key(|e| (e["dir"] != true, e["name"].as_str().unwrap_or("").to_lowercase()));
    Ok(Json(json!(v)))
}

pub async fn send_file(p: &std::path::Path, name: &str, hold: Option<tempfile::TempPath>) -> Res<Response> {
    let f = tokio::fs::File::open(p).await.map_err(|_| anyhow::anyhow!("file not found"))?;
    let m = f.metadata().await?;
    if !m.is_file() {
        return Err(anyhow::anyhow!("not a file").into());
    }
    // The temporary file, if any, is deleted when the stream ends.
    let s = tokio_util::io::ReaderStream::with_capacity(f, 65536).map(move |c| {
        let _ = &hold;
        c
    });
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._- ".contains(c) { c } else { '_' }).collect();
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_LENGTH, m.len().to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{safe}\""))],
        Body::from_stream(s),
    )
        .into_response())
}
pub async fn read(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<P>) -> Res<Response> {
    let (_, p) = at(&api, &a, &id, &q.path)?;
    send_file(&p, &p.file_name().unwrap_or_default().to_string_lossy(), None).await
}

/// Stream a request body to a temporary file on the data volume.
pub async fn receive(api: &Api, body: Body) -> anyhow::Result<tempfile::TempPath> {
    let t = tempfile::NamedTempFile::new_in(api.app.data.join("tmp"))?.into_temp_path();
    let mut f = tokio::fs::File::create(&t).await?;
    let mut s = body.into_data_stream();
    let free = crate::host::disk(&api.app.data).1 << 20;
    let mut n = 0u64;
    while let Some(c) = s.next().await {
        let c = c?;
        n += c.len() as u64;
        if free > 0 && n + (1 << 30) > free {
            anyhow::bail!("not enough disk space for this upload");
        }
        f.write_all(&c).await?;
    }
    f.flush().await?;
    Ok(t)
}

pub async fn write(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<P>, body: Body) -> Res {
    let (s, p) = at(&api, &a, &id, &q.path)?;
    if p.is_dir() {
        return Err(anyhow::anyhow!("a folder with this name exists").into());
    }
    let t = receive(&api, body).await?;
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    // Keep the previous version of an edited configuration file.
    if p.metadata().is_ok_and(|m| m.is_file() && m.len() < 4 << 20) {
        let keep = s.root.join("replaced/edits");
        std::fs::create_dir_all(&keep)?;
        std::fs::copy(&p, keep.join(format!("{}-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), p.file_name().unwrap_or_default().to_string_lossy())))?;
    }
    std::fs::copy(&t, &p)?;
    ok()
}
pub async fn remove(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<P>) -> Res {
    let (s, p) = at(&api, &a, &id, &q.path)?;
    if is_root(&s, &p) {
        return Err(anyhow::anyhow!("the server folder itself cannot be deleted here").into());
    }
    if s.state().active() && p.is_dir() {
        return Err(anyhow::anyhow!("stop the server before deleting folders").into());
    }
    if p.is_dir() { std::fs::remove_dir_all(&p)? } else { std::fs::remove_file(&p)? }
    ok()
}

#[derive(Deserialize)]
pub struct Op {
    op: String,
    path: String,
    #[serde(default)]
    to: String,
}
pub async fn op(State(api): S, a: Auth, Path(id): Path<String>, Json(o): Json<Op>) -> Res {
    let (s, p) = at(&api, &a, &id, &o.path)?;
    let dest = if o.op == "mkdir" { p.clone() } else { safe_join(&s.dir(), &o.to)? };
    if o.op != "mkdir" && o.op != "unzip" && (is_root(&s, &p) || dest.exists()) {
        return Err(anyhow::anyhow!("a file with this name already exists").into());
    }
    if dest.starts_with(&p) && o.op == "copy" {
        return Err(anyhow::anyhow!("a folder cannot be copied into itself").into());
    }
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        if let Some(d) = dest.parent().filter(|_| o.op != "mkdir") {
            std::fs::create_dir_all(d)?;
        }
        match o.op.as_str() {
            "mkdir" => std::fs::create_dir_all(&p)?,
            "move" => std::fs::rename(&p, &dest)?,
            "copy" if p.is_dir() => crate::app::copy_dir(&p, &dest)?,
            "copy" => {
                std::fs::copy(&p, &dest)?;
            }
            "zip" => {
                anyhow::ensure!(p.is_dir(), "choose a folder to compress");
                anyhow::ensure!(!dest.starts_with(&p), "save the archive outside the folder");
                zmf_backup::zip_dir(&p, &dest, &|_| {})?;
            }
            "unzip" => {
                zmf_security::extract_zip(&p, &dest, "", &Default::default())?;
            }
            x => anyhow::bail!("unknown operation '{x}'"),
        }
        Ok(())
    })
    .await??;
    ok()
}
pub async fn nbt(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<P>) -> Res {
    let (_, p) = at(&api, &a, &id, &q.path)?;
    if p.metadata()?.len() > 16 << 20 {
        return Err(anyhow::anyhow!("this file is too large to inspect").into());
    }
    Ok(Json(zmf_worldvision::nbt::read_file(&p)?.to_json()))
}

/// The world as last saved by the server. Use "save" first for the newest state.
pub async fn export_world(State(api): S, a: Auth, Path(id): Path<String>) -> Res<Response> {
    a.need(Role::Admin)?;
    let s = api.app.server(&id)?;
    if !s.world.world_dir().is_dir() {
        return Err(anyhow::anyhow!("world not found: start the server once to generate it").into());
    }
    let _g = s.op.try_lock().map_err(|_| anyhow::anyhow!("another operation is still running on this server"))?;
    let running = s.state() == zmf_protocol::ServerState::Running;
    if running {
        s.send_and_wait(&["save-off", "save-all flush"], &["Saved the game", "Saved the world"], Duration::from_secs(120)).await?;
    }
    let (w, tmp) = (s.world.world_dir(), api.app.data.join("tmp"));
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let t = tempfile::NamedTempFile::new_in(tmp)?.into_temp_path();
        zmf_backup::zip_dir(&w, &t, &|_| {})?;
        Ok(t)
    })
    .await;
    if running {
        s.send("save-on").await.ok();
    }
    let t = r??;
    let p = t.to_path_buf();
    send_file(&p, &format!("{}-world.zip", s.name()), Some(t)).await
}
pub async fn import_world(State(api): S, a: Auth, Path(id): Path<String>, body: Body) -> Res {
    a.need(Role::Admin)?;
    let s = api.app.server(&id)?;
    let t = receive(&api, body).await?;
    api.app.import_world(&s, t.to_path_buf()).await?;
    ok()
}
