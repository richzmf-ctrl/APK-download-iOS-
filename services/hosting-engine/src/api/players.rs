use super::*;
use axum::extract::Path;
use serde::Deserialize;
use std::collections::BTreeMap;
use zmf_playertracking as tracking;
use zmf_protocol::ServerState;
use zmf_security::valid_player_name;

fn names_in(dir: &std::path::Path, f: &str) -> Vec<Value> {
    std::fs::read(dir.join(f)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub async fn list(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Moderator)?;
    let s = api.app.server(&id)?;
    let d = s.dir();
    let has = |l: &[Value], n: &str| l.iter().any(|e| e["name"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(n)));
    let (white, ops, bans) = (names_in(&d, "whitelist.json"), names_in(&d, "ops.json"), names_in(&d, "banned-players.json"));
    let online = s.rt.lock().unwrap().players.clone();
    // name → (uuid, last joined, seconds played, as seen by this engine)
    let mut all: BTreeMap<String, (Option<String>, Option<i64>, Option<i64>)> = BTreeMap::new();
    for (u, n) in tracking::known_names(&d) {
        all.insert(n, (Some(u), None, None));
    }
    for b in &bans {
        if let Some(n) = b["name"].as_str() {
            all.entry(n.into()).or_insert((b["uuid"].as_str().map(String::from), None, None));
        }
    }
    for (n, u, j, t) in api.app.db.session_totals(&id)? {
        let e = all.entry(n).or_default();
        e.0 = e.0.take().or(u);
        (e.1, e.2) = (Some(j), Some(t));
    }
    for (n, o) in &online {
        let e = all.entry(n.clone()).or_default();
        e.0 = e.0.take().or(o.uuid.clone());
    }
    let mut v: Vec<Value> = all
        .into_iter()
        .map(|(n, (u, j, t))| json!({"online": online.contains_key(&n), "since": online.get(&n).map(|o| o.since), "whitelisted": has(&white, &n), "op": has(&ops, &n), "banned": has(&bans, &n), "name": n, "uuid": u, "last_joined": j, "tracked_secs": t}))
        .collect();
    v.sort_by_key(|p| (p["online"] != true, p["name"].as_str().unwrap_or("").to_lowercase()));
    Ok(Json(json!(v)))
}

pub async fn detail(State(api): S, a: Auth, Path((id, uuid)): Path<(String, String)>) -> Res {
    a.need(Role::Moderator)?;
    let s = api.app.server(&id)?;
    let mut v = tracking::detail(&s.world.world_dir(), &uuid)?;
    if let Some(n) = tracking::known_names(&s.dir()).get(&uuid) {
        v["sessions"] = json!(api.app.db.session_history(&id, n)?);
        v["name"] = json!(n);
    }
    if a.0.role < s.cfg().map.tracking_min_role {
        v["last_position"] = Value::Null;
    }
    Ok(Json(v))
}

pub async fn positions(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    let s = api.app.server(&id)?;
    a.need(s.cfg().map.tracking_min_role)?;
    Ok(Json(json!(tokio::task::spawn_blocking(move || s.positions()).await?)))
}

pub async fn head(State(api): S, _a: Auth, Path(uuid): Path<String>) -> Res<Response> {
    let b = api.app.heads.get(&uuid.to_lowercase()).await.map_err(|e| Error(StatusCode::NOT_FOUND, format!("{e:#}")))?;
    Ok(([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, max-age=3600")], b).into_response())
}

#[derive(Deserialize)]
pub struct Action {
    action: String,
    player: String,
    #[serde(default)]
    value: String,
}
/// Build the console command for a player action. All parts are validated first.
fn command(p: &Action) -> Result<(String, Role), Error> {
    let bad = |m: &str| Error(StatusCode::BAD_REQUEST, m.into());
    if !valid_player_name(&p.player) {
        return Err(bad("invalid player name"));
    }
    let n = &p.player;
    let reason: String = p.value.chars().filter(|c| !c.is_control()).take(200).collect();
    Ok(match p.action.as_str() {
        "kick" => (format!("kick {n} {reason}"), Role::Moderator),
        "ban" => (format!("ban {n} {reason}"), Role::Moderator),
        "unban" => (format!("pardon {n}"), Role::Moderator),
        "whitelist_add" => (format!("whitelist add {n}"), Role::Moderator),
        "whitelist_remove" => (format!("whitelist remove {n}"), Role::Moderator),
        "op" => (format!("op {n}"), Role::Admin),
        "deop" => (format!("deop {n}"), Role::Admin),
        "gamemode" if ["survival", "creative", "adventure", "spectator"].contains(&p.value.as_str()) => (format!("gamemode {} {n}", p.value), Role::Admin),
        "teleport" => {
            let to: Vec<&str> = p.value.split_whitespace().collect();
            let coords = to.len() == 3 && to.iter().all(|c| c.parse::<f64>().is_ok_and(|v| v.abs() <= 3e7));
            if !coords && !(to.len() == 1 && valid_player_name(to[0])) {
                return Err(bad("enter X Y Z or another player's name"));
            }
            (format!("tp {n} {}", to.join(" ")), Role::Admin)
        }
        _ => return Err(bad("unknown player action")),
    })
}
pub async fn action(State(api): S, a: Auth, Path(id): Path<String>, Json(p): Json<Action>) -> Res {
    let (cmd, role) = command(&p)?;
    a.need(role)?;
    let s = api.app.server(&id)?;
    if s.state() != ServerState::Running {
        return Err(anyhow::anyhow!("start the server first").into());
    }
    s.log(&api.app, "COMMAND", format!("> {}", cmd.trim()));
    s.send(&cmd).await?;
    api.app.db.audit(&a.0.name, "", &format!("PLAYER {}", s.name()), 200, cmd.trim());
    ok()
}

// ---- SMP applications ----

pub async fn form(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Moderator)?;
    let f = api.app.db.get::<crate::community::Form>("form", &id).unwrap_or_default();
    let st = api.app.settings.read().unwrap().clone();
    Ok(Json(json!({"form": f, "listener_enabled": st.community_enabled, "port": st.community_port})))
}
pub async fn set_form(State(api): S, a: Auth, Path(id): Path<String>, Json(mut f): Json<crate::community::Form>) -> Res {
    a.need(Role::Admin)?;
    api.app.server(&id)?;
    f.check()?;
    // The invitation token is chosen by the engine so that it cannot be guessed.
    let old = api.app.db.get::<crate::community::Form>("form", &id).unwrap_or_default();
    f.token = if old.token.is_empty() || f.token == "new" { zmf_security::new_token()[..24].to_string() } else { old.token };
    f.server_id = id.clone();
    api.app.db.put("form", &id, &f)?;
    Ok(Json(json!(f)))
}
pub async fn applications(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    a.need(Role::Moderator)?;
    Ok(Json(json!(api.app.db.applications(&id)?)))
}
#[derive(Deserialize)]
pub struct Decision {
    status: String,
}
pub async fn decide(State(api): S, a: Auth, Path((id, ap)): Path<(String, String)>, Json(d): Json<Decision>) -> Res {
    a.need(Role::Moderator)?;
    if !["accepted", "rejected", "pending"].contains(&d.status.as_str()) {
        return Err(anyhow::anyhow!("unknown decision").into());
    }
    let s = api.app.server(&id)?;
    let app = api.app.db.applications(&id)?.into_iter().find(|x| x["id"] == ap.as_str()).ok_or(anyhow::anyhow!("application not found"))?;
    let player = app["player"].as_str().unwrap_or("").to_string();
    let mut whitelisted = "no";
    if d.status == "accepted" && app["kind"] != "staff" && valid_player_name(&player) {
        let cmd = format!("whitelist add {player}");
        if s.state() == ServerState::Running {
            s.send(&cmd).await?;
            whitelisted = "now";
        } else {
            api.app.edit(&s, |c| if !c.first_run_commands.contains(&cmd) { c.first_run_commands.push(cmd) })?;
            whitelisted = "next_start";
        }
    }
    api.app.db.set_application(&id, &ap, &d.status)?;
    Ok(Json(json!({"ok": true, "whitelisted": whitelisted})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_are_validated() {
        let c = |a: &str, p: &str, v: &str| command(&Action { action: a.into(), player: p.into(), value: v.into() }).map(|c| c.0).ok();
        assert_eq!(c("teleport", "Steve", "1 64 -3").unwrap(), "tp Steve 1 64 -3");
        assert_eq!(c("kick", "Steve", "bye\nop Eve").unwrap(), "kick Steve byeop Eve");
        assert!(c("ban", "@a", "").is_none());
        assert!(c("teleport", "Steve", "1 2").is_none());
        assert!(c("gamemode", "Steve", "god").is_none());
    }
}
