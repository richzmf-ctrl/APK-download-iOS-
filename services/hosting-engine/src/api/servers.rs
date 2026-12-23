use super::*;
use crate::props;
use axum::body::Bytes;
use axum::extract::{Path, Query};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use zmf_networking as net;
use zmf_protocol::*;

pub async fn list(State(api): S, _a: Auth) -> Res {
    Ok(Json(json!(api.app.list().iter().map(|s| api.app.view(s)).collect::<Vec<_>>())))
}
pub async fn create(State(api): S, a: Auth, Json(r): Json<CreateServer>) -> Res {
    a.need(Role::Admin)?;
    let s = api.app.create(r, None).await?;
    Ok(Json(api.app.view(&s)))
}
pub async fn get(State(api): S, _a: Auth, Path(id): Path<String>) -> Res {
    Ok(Json(api.app.view(&*api.app.server(&id)?)))
}

#[derive(Deserialize)]
pub struct Patch {
    name: Option<String>,
    description: Option<String>,
    category: Option<String>,
    public: Option<bool>,
    port: Option<u16>,
    public_address: Option<String>,
    resources: Option<Resources>,
    automation: Option<Automation>,
    map: Option<MapSettings>,
}
pub async fn patch(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<Patch>) -> Res {
    a.need(Role::Admin)?;
    let s = api.app.server(&id)?;
    let bad = |m: &str| Error(StatusCode::BAD_REQUEST, m.into());
    if p.name.as_ref().is_some_and(|n| n.trim().is_empty() || n.chars().count() > 60 || n.chars().any(|c| c.is_control())) {
        return Err(bad("enter a name of up to 60 characters"));
    }
    if let Some(port) = p.port {
        if port < 1024 {
            return Err(bad("use a port of 1024 or higher"));
        }
        if port != s.cfg().port && s.state().active() {
            return Err(bad("stop the server before changing its port"));
        }
        if let Some(o) = api.app.list().iter().find(|o| o.id != id && o.cfg().port == port) {
            return Err(bad(&format!("port {port} already belongs to {}", o.name())));
        }
    }
    if let Some(r) = &p.resources {
        if !(512..=65536).contains(&r.max_heap_mb) {
            return Err(bad("memory must be between 512 MB and 64 GB"));
        }
        zmf_security::validate_jvm_args(&r.extra_jvm_args)?;
    }
    if let Some(x) = &p.automation {
        let t = &x.daily_restart;
        if !t.is_empty() && (t.len() != 5 || chrono::NaiveTime::parse_from_str(t, "%H:%M").is_err()) {
            return Err(bad("the restart time must look like 04:30"));
        }
        if !x.backup_copy_to.is_empty() {
            a.need(Role::Owner)?;
            if !std::path::Path::new(&x.backup_copy_to).is_absolute() {
                return Err(bad("the extra backup folder must be a full path"));
            }
        }
    }
    let c = api.app.edit(&s, |c| {
        macro_rules! set { ($($f:ident),*) => { $(if let Some(v) = p.$f { c.$f = v; })* } }
        set!(name, description, category, public, port, public_address, resources, automation, map);
    })?;
    Ok(Json(json!(c)))
}
#[derive(Deserialize)]
pub struct Confirm {
    confirm: String,
}
pub async fn remove(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<Confirm>) -> Res {
    a.need(Role::Owner)?;
    api.app.delete(&api.app.server(&id)?, &q.confirm).await?;
    ok()
}

#[derive(Deserialize)]
pub struct Action {
    action: String,
}
pub async fn action(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<Action>) -> Res {
    a.need(Role::Admin)?;
    let app = &api.app;
    let s = app.server(&id)?;
    match p.action.as_str() {
        "start" => app.start(&s).await?,
        "stop" | "restart" => {
            // Shutting down can outlast a phone's request timeout; progress arrives as events.
            let (app, s, again) = (app.clone(), s.clone(), p.action == "restart");
            tokio::spawn(async move {
                let r = if again { app.restart(&s).await } else { app.stop(&s).await };
                if let Err(e) = r {
                    s.log(&app, "ERROR", format!("[ZMF] {e:#}"));
                }
            });
        }
        "kill" => s.kill().await?,
        "save" => s.send_and_wait(&["save-all flush"], &["Saved the game", "Saved the world"], Duration::from_secs(60)).await?,
        "archive" | "unarchive" => {
            if s.state().active() {
                return Err(anyhow::anyhow!("stop the server first").into());
            }
            app.edit(&s, |c| c.archived = p.action == "archive")?;
        }
        "retry_install" => app.retry_install(&s)?,
        x => return Err(anyhow::anyhow!("unknown action '{x}'").into()),
    }
    ok()
}
#[derive(Deserialize)]
pub struct Update {
    version: String,
    loader_version: Option<String>,
}
pub async fn update(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<Update>) -> Res {
    a.need(Role::Admin)?;
    api.app.update(&api.app.server(&id)?, p.version, p.loader_version).await?;
    ok()
}
#[derive(Deserialize)]
pub struct Named {
    name: String,
}
pub async fn duplicate(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<Named>) -> Res {
    a.need(Role::Admin)?;
    let n = api.app.duplicate(&api.app.server(&id)?, &p.name).await?;
    Ok(Json(api.app.view(&n)))
}

#[derive(Deserialize)]
pub struct Command {
    command: String,
}
pub async fn command(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<Command>) -> Res {
    a.need(Role::Admin)?;
    let s = api.app.server(&id)?;
    let c = zmf_security::sanitize_command(&p.command)?;
    s.log(&api.app, "COMMAND", format!("> {c}"));
    api.app.db.audit(&a.0.name, "", &format!("CONSOLE {}", s.name()), 200, &c);
    if c == "stop" {
        // Typed "stop" must count as intentional, or crash recovery would undo it.
        let app = api.app.clone();
        tokio::spawn(async move { app.stop(&s).await });
        return ok();
    }
    s.send_typed(&c).await?;
    ok()
}
#[derive(Deserialize)]
pub struct ConsoleQ {
    #[serde(default)]
    after: u64,
}
pub async fn console(State(api): S, a: Auth, Path(id): Path<String>, Query(q): Query<ConsoleQ>) -> Res {
    a.need(Role::Moderator)?;
    let s = api.app.server(&id)?;
    let c = s.console.lock().unwrap();
    Ok(Json(json!(c.iter().filter(|l| l.n > q.after).collect::<Vec<_>>())))
}
pub async fn metrics(State(api): S, _a: Auth, Path(id): Path<String>) -> Res {
    let s = api.app.server(&id)?;
    let rt = s.rt.lock().unwrap();
    Ok(Json(json!(rt.metrics)))
}

pub async fn properties(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Admin)?;
    let mut p = props::read(&api.app.server(&id)?.dir());
    p.retain(|k, _| !k.contains("password") && !k.contains("secret"));
    Ok(Json(json!(p)))
}
pub async fn set_properties(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<BTreeMap<String, String>>) -> Res {
    a.need(Role::Admin)?;
    props::validate(&p)?;
    let s = api.app.server(&id)?;
    // The running server would overwrite the file from memory.
    if s.state().active() {
        return Err(anyhow::anyhow!("stop the server first").into());
    }
    props::write(&s.dir(), &p)?;
    if p.contains_key("level-name") {
        s.world.set_level(&s.level_name());
        s.scan_now.store(true, Ordering::Relaxed);
    }
    ok()
}
pub async fn icon(State(api): S, _a: Auth, Path(id): Path<String>) -> Res<Response> {
    let b = std::fs::read(api.app.server(&id)?.dir().join("server-icon.png")).map_err(|_| Error(StatusCode::NOT_FOUND, "no icon".into()))?;
    Ok(([(header::CONTENT_TYPE, "image/png")], b).into_response())
}
pub async fn set_icon(State(api): S, a: Auth, Path(id): Path<String>, b: Bytes) -> Res {
    a.need(Role::Admin)?;
    // Minecraft only accepts 64×64 PNG icons.
    let (w, h, _) = zmf_worldvision::render::decode_png(&b).map_err(|_| anyhow::anyhow!("the icon must be a PNG image"))?;
    if (w, h) != (64, 64) {
        return Err(anyhow::anyhow!("the icon must be 64×64 pixels").into());
    }
    let s = api.app.server(&id)?;
    std::fs::write(s.dir().join("server-icon.png"), &b)?;
    api.app.push(Role::Readonly, json!({"type": "server_changed", "server_id": id}));
    ok()
}

pub async fn network(State(api): S, _a: Auth, Path(id): Path<String>) -> Res {
    let c = api.app.server(&id)?.cfg();
    let lan: Vec<String> = net::local_addresses().iter().filter(|i| i.is_ipv4()).map(|i| if c.port == 25565 { i.to_string() } else { format!("{i}:{}", c.port) }).collect();
    Ok(Json(json!({"port": c.port, "lan": lan, "public_address": c.public_address, "listening": net::ping(&format!("127.0.0.1:{}", c.port)).await.ok()})))
}
/// Contacts api.ipify.org and api.mcsrvstat.us, so it only runs when the user asks.
pub async fn network_check(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Moderator)?;
    let c = api.app.server(&id)?.cfg();
    let http = &api.app.ctx.versions.http;
    let ip = net::public_ip(http).await;
    let address = match (&ip, c.public_address.is_empty()) {
        (_, false) => c.public_address.clone(),
        (Ok(i), _) => format!("{i}:{}", c.port),
        (Err(e), _) => return Err(anyhow::anyhow!("could not determine the public address: {e:#}").into()),
    };
    let reach = net::external_check(http, &address).await;
    Ok(Json(json!({
        "address": address, "public_ip": ip.ok(), "reachable": reach.as_ref().ok(), "error": reach.as_ref().err().map(|e| format!("{e:#}")),
        "srv": if c.public_address.is_empty() { None } else { net::srv(c.public_address.split(':').next().unwrap_or("")).await.map(|s| format!("{}:{}", s.0, s.1)) },
    })))
}

pub async fn backups(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Moderator)?;
    Ok(Json(json!(zmf_backup::list(&api.app.server(&id)?.backups()))))
}
#[derive(Deserialize)]
pub struct Note {
    #[serde(default)]
    note: String,
}
/// Runs in the background; completion or failure arrives as an event.
pub async fn make_backup(State(api): S, a: Auth, Path(id): Path<String>, Json(n): Json<Note>) -> Res {
    a.need(Role::Admin)?;
    let (app, s) = (api.app.clone(), api.app.server(&id)?);
    if s.op.try_lock().is_err() {
        return Err(anyhow::anyhow!("another operation is still running on this server").into());
    }
    tokio::spawn(async move { app.backup(&s, "manual", &n.note).await.ok() });
    ok()
}
pub async fn delete_backup(State(api): S, a: Auth, Path((id, b)): Path<(String, String)>) -> Res {
    a.need(Role::Admin)?;
    zmf_backup::delete(&api.app.server(&id)?.backups(), &b)?;
    ok()
}
pub async fn verify(State(api): S, a: Auth, Path((id, b)): Path<(String, String)>) -> Res {
    a.need(Role::Admin)?;
    let d = api.app.server(&id)?.backups();
    tokio::task::spawn_blocking(move || zmf_backup::verify(&d, &b)).await??;
    ok()
}
pub async fn restore(State(api): S, a: Auth, Path((id, b)): Path<(String, String)>) -> Res {
    a.need(Role::Admin)?;
    let kept = api.app.restore(&api.app.server(&id)?, &b).await?;
    Ok(Json(json!({"ok": true, "previous_files": kept})))
}
pub async fn download_backup(State(api): S, a: Auth, Path((id, b)): Path<(String, String)>) -> Res<Response> {
    a.need(Role::Admin)?;
    let p = zmf_backup::path_of(&api.app.server(&id)?.backups(), &b)?;
    super::files::send_file(&p, &format!("{b}.zip"), None).await
}
