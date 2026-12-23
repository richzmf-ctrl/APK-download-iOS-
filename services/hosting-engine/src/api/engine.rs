use super::*;
use crate::app::Settings;
use axum::extract::{Path, Query};
use serde::{Deserialize, Serialize};
use zmf_adapters as adapters;
use zmf_networking as net;
use zmf_protocol::{Software, API_VERSION, MAX_ACTIVE_SERVERS};

pub async fn info() -> Json<Value> {
    Json(json!({"product": "ZMF Server Hosting", "version": env!("CARGO_PKG_VERSION"), "api": API_VERSION}))
}

#[derive(Deserialize)]
pub struct Pair {
    code: String,
    device: String,
}
pub async fn pair(State(api): S, ConnectInfo(ip): ConnectInfo<SocketAddr>, Json(p): Json<Pair>) -> Res {
    let ip = ip.ip().to_string();
    {
        let g = api.guard.lock().unwrap();
        // A second, global bucket stops guessing spread over many addresses.
        if g.blocked(&ip) || g.blocked("*") {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts. Try again in ten minutes".into()));
        }
    }
    let Some((token, who)) = api.app.db.redeem(&p.code, &p.device)? else {
        let mut g = api.guard.lock().unwrap();
        g.hit(&ip);
        g.hit("*");
        api.app.db.audit(&p.device.chars().take(60).collect::<String>(), "none", "PAIR refused", 401, &ip);
        return Err(Error(StatusCode::UNAUTHORIZED, "this pairing code is wrong, used or expired".into()));
    };
    api.app.db.audit(&who.name, json!(who.role).as_str().unwrap(), "PAIR", 200, &ip);
    api.app.event("device_paired", None, &format!("{} was paired", who.name), json!(who.role).as_str().unwrap());
    Ok(Json(json!({"token": token, "role": who.role, "device_id": who.id, "engine_name": api.app.settings.read().unwrap().engine_name})))
}

pub async fn me(a: Auth) -> Res {
    Ok(Json(json!({"id": a.0.id, "name": a.0.name, "role": a.0.role})))
}

pub async fn status(State(api): S, _a: Auth) -> Res {
    let app = &api.app;
    let servers: Vec<_> = app.list().iter().map(|s| app.view(s)).collect();
    let active = app.list().iter().filter(|s| s.state().active()).count();
    let players: usize = app.list().iter().map(|s| s.rt.lock().unwrap().players.len()).sum();
    Ok(Json(json!({
        "engine_name": app.settings.read().unwrap().engine_name, "version": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS,
        "uptime_secs": app.started.elapsed().as_secs(), "host": app.host.stats(), "servers": servers, "active": active, "max_active": MAX_ACTIVE_SERVERS, "players": players,
    })))
}

#[derive(Deserialize)]
pub struct EventQ {
    #[serde(default)]
    after: i64,
    limit: Option<i64>,
}
pub async fn events(State(api): S, _a: Auth, Query(q): Query<EventQ>) -> Res {
    Ok(Json(json!(api.app.db.events(q.after, q.limit.unwrap_or(100).clamp(1, 500))?)))
}
pub async fn audit(State(api): S, a: Auth) -> Res {
    a.need(Role::Owner)?;
    Ok(Json(json!(api.app.db.audit_log(300)?)))
}

pub async fn settings(State(api): S, a: Auth) -> Res {
    a.need(Role::Admin)?;
    let mut v = json!(*api.app.settings.read().unwrap());
    // The key itself never leaves the engine.
    v["curseforge_key"] = json!("");
    v["curseforge_configured"] = json!(!api.app.settings.read().unwrap().curseforge_key.is_empty());
    v["fingerprint"] = json!(api.app.fingerprint);
    Ok(Json(v))
}
pub async fn set_settings(State(api): S, a: Auth, Json(p): Json<serde_json::Map<String, Value>>) -> Res {
    a.need(Role::Owner)?;
    let mut v = json!(*api.app.settings.read().unwrap());
    for (k, x) in p {
        let known = v.get(&k).is_some();
        // An empty key means "unchanged"; null clears it.
        if k == "curseforge_key" && x == "" {
            continue;
        }
        if known {
            v[&k] = if k == "curseforge_key" && x.is_null() { json!("") } else { x };
        }
    }
    let s: Settings = serde_json::from_value(v)?;
    s.bind.parse::<std::net::IpAddr>().map_err(|_| anyhow::anyhow!("invalid listen address"))?;
    api.app.db.put("settings", "engine", &s)?;
    *api.app.settings.write().unwrap() = s;
    ok()
}

pub async fn devices(State(api): S, a: Auth) -> Res {
    a.need(Role::Owner)?;
    Ok(Json(json!(api.app.db.devices()?)))
}
pub async fn revoke(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    // Anyone may sign their own device out.
    if a.0.id != id {
        a.need(Role::Owner)?;
    }
    if !api.app.db.revoke(&id)? {
        return Err(anyhow::anyhow!("device not found").into());
    }
    api.app.push(Role::Readonly, json!({"type": "revoked", "device_id": id}));
    ok()
}
#[derive(Deserialize)]
pub struct NewCode {
    role: Role,
}
pub async fn pairing_code(State(api): S, a: Auth, Json(p): Json<NewCode>) -> Res {
    a.need(Role::Owner)?;
    let code = api.app.db.new_pairing(p.role, 600)?;
    Ok(Json(json!({"code": code, "expires_in": 600, "fingerprint": api.app.fingerprint, "port": api.app.settings.read().unwrap().api_port, "addresses": net::local_addresses()})))
}

pub async fn software(_a: Auth) -> Res {
    Ok(Json(json!(Software::ALL.map(|s| json!({"id": s, "content": s.content_dir()})))))
}
#[derive(Deserialize)]
pub struct VersionQ {
    software: Software,
    #[serde(default)]
    snapshots: bool,
    version: Option<String>,
}
pub async fn versions(State(api): S, _a: Auth, Query(q): Query<VersionQ>) -> Res {
    Ok(Json(json!(adapters::game_versions(&api.app.ctx, q.software, q.snapshots).await?)))
}
pub async fn loaders(State(api): S, _a: Auth, Query(q): Query<VersionQ>) -> Res {
    let v = q.version.unwrap_or_default();
    let mut l = adapters::loader_versions(&api.app.ctx, q.software, &v).await?;
    l.truncate(100);
    Ok(Json(json!(l)))
}

// ---- Mode B: servers hosted elsewhere ----

#[derive(Clone, Serialize, Deserialize)]
pub struct External {
    #[serde(default)]
    id: String,
    name: String,
    address: String,
    /// Host for RCON; must be a LAN or VPN address.
    #[serde(default)]
    rcon_host: String,
    #[serde(default)]
    rcon_port: u16,
    #[serde(default)]
    rcon_password: String,
    /// Pterodactyl-compatible panel.
    #[serde(default)]
    panel_url: String,
    #[serde(default)]
    panel_server: String,
    #[serde(default)]
    panel_key: String,
}
impl External {
    fn rcon(&self) -> bool {
        self.rcon_port > 0 && !self.rcon_password.is_empty()
    }
    fn panel(&self) -> bool {
        !self.panel_url.is_empty() && !self.panel_key.is_empty()
    }
    fn view(&self) -> Value {
        json!({"id": self.id, "name": self.name, "address": self.address, "capabilities": {"status": true, "command": self.rcon() || self.panel(), "power": self.panel(), "resources": self.panel(), "map": false}})
    }
    async fn call(&self, api: &Api, post: Option<Value>, path: &str) -> anyhow::Result<Value> {
        let url = format!("{}/api/client/servers/{}/{path}", self.panel_url.trim_end_matches('/'), self.panel_server);
        let h = &api.app.ctx.versions.http;
        let r = match post {
            Some(b) => h.post(url).json(&b),
            None => h.get(url),
        };
        let r = r.bearer_auth(&self.panel_key).header("Accept", "application/json").send().await?.error_for_status()?;
        Ok(r.json().await.unwrap_or(Value::Null))
    }
}
fn external(api: &Api, id: &str) -> anyhow::Result<External> {
    api.app.db.get("external", id).ok_or(anyhow::anyhow!("connection not found"))
}
pub async fn externals(State(api): S, _a: Auth) -> Res {
    Ok(Json(json!(api.app.db.all::<External>("external").iter().map(External::view).collect::<Vec<_>>())))
}
pub async fn add_external(State(api): S, a: Auth, Json(mut e): Json<External>) -> Res {
    a.need(Role::Admin)?;
    if e.name.trim().is_empty() || e.address.trim().is_empty() {
        return Err(anyhow::anyhow!("a name and address are required").into());
    }
    if !e.panel_url.is_empty() && !e.panel_url.starts_with("https://") {
        return Err(anyhow::anyhow!("the panel address must use https").into());
    }
    if !e.panel_server.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(anyhow::anyhow!("invalid panel server id").into());
    }
    e.id = uuid::Uuid::new_v4().to_string();
    api.app.db.put("external", &e.id, &e)?;
    Ok(Json(e.view()))
}
pub async fn del_external(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Admin)?;
    api.app.db.del("external", &id)?;
    ok()
}
pub async fn external_status(State(api): S, _a: Auth, Path(id): Path<String>) -> Res {
    let e = external(&api, &id)?;
    let mut v = e.view();
    match net::ping(&e.address).await {
        Ok(p) => v["status"] = json!(p),
        Err(x) => v["status_error"] = json!(format!("{x:#}")),
    }
    if e.panel() {
        match e.call(&api, None, "resources").await {
            Ok(r) => v["resources"] = r["attributes"].clone(),
            Err(x) => v["panel_error"] = json!(format!("{x:#}")),
        }
    }
    Ok(Json(v))
}
#[derive(Deserialize)]
pub struct Cmd {
    command: String,
}
pub async fn external_command(State(api): S, a: Auth, Path(id): Path<String>, Json(c): Json<Cmd>) -> Res {
    a.need(Role::Admin)?;
    let e = external(&api, &id)?;
    let c = zmf_security::sanitize_command(&c.command)?;
    if e.rcon() {
        let host = if e.rcon_host.is_empty() { e.address.split(':').next().unwrap_or("") } else { &e.rcon_host };
        return Ok(Json(json!({"output": net::rcon::command(host, e.rcon_port, &e.rcon_password, &c).await?})));
    }
    if e.panel() {
        e.call(&api, Some(json!({"command": c})), "command").await?;
        return Ok(Json(json!({"output": null})));
    }
    Err(anyhow::anyhow!("this connection has no console access. Add RCON or panel credentials").into())
}
#[derive(Deserialize)]
pub struct Power {
    signal: String,
}
pub async fn external_power(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<Power>) -> Res {
    a.need(Role::Admin)?;
    let e = external(&api, &id)?;
    if !e.panel() || !["start", "stop", "restart"].contains(&p.signal.as_str()) {
        return Err(anyhow::anyhow!("power control needs a hosting-panel connection").into());
    }
    e.call(&api, Some(json!({"signal": p.signal})), "power").await?;
    ok()
}
