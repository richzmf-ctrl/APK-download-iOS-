//! Public SMP application form on its own port. It shares nothing with the management API
//! except the database, and can only append a pending application.
use crate::app::App;
use anyhow::{ensure, Result};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::response::Html;
use axum::routing::get;
use axum::Router;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zmf_security::{valid_player_name, RateLimiter};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Form {
    pub server_id: String,
    pub token: String,
    pub open: bool,
    pub title: String,
    pub intro: String,
    pub rules: String,
    pub questions: Vec<String>,
    pub staff_open: bool,
    /// Shown to applicants; staff check it by hand.
    pub social_requirement: String,
}

impl Form {
    pub fn check(&self) -> Result<()> {
        ensure!(self.questions.len() <= 20 && self.questions.iter().all(|q| q.len() <= 300), "at most 20 questions of 300 characters");
        ensure!(self.title.len() <= 200 && self.intro.len() <= 4000 && self.rules.len() <= 8000 && self.social_requirement.len() <= 500, "the form text is too long");
        Ok(())
    }
}

struct C {
    app: Arc<App>,
    limit: Mutex<RateLimiter>,
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/join/{token}", get(show).post(submit))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(Arc::new(C { app, limit: Mutex::new(RateLimiter::new(5, Duration::from_secs(3600))) }))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}
fn page(title: &str, body: &str) -> Html<String> {
    Html(format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>{0}</title>\
<style>:root{{color-scheme:light dark}}body{{font:16px/1.5 system-ui;max-width:38rem;margin:2rem auto;padding:0 1rem}}label{{display:block;margin:1rem 0 .25rem;font-weight:600}}\
input[type=text],textarea,select{{width:100%;box-sizing:border-box;font:inherit;padding:.6rem;border:1px solid #8888;border-radius:.5rem}}button{{font:inherit;font-weight:600;margin-top:1.5rem;padding:.7rem 1.4rem;border:0;border-radius:.6rem;background:#1f8f4e;color:#fff}}\
.box{{white-space:pre-wrap;border-left:3px solid #1f8f4e;padding-left:1rem}}</style><h1>{0}</h1>{1}</html>",
        esc(title), body
    ))
}
fn find(app: &App, token: &str) -> Option<Form> {
    app.db.all::<Form>("form").into_iter().find(|f| f.open && !f.token.is_empty() && f.token == token)
}
fn title(app: &App, f: &Form) -> String {
    if f.title.is_empty() { app.server(&f.server_id).map_or("Join our SMP".into(), |s| format!("Join {}", s.name())) } else { f.title.clone() }
}

async fn show(State(c): State<Arc<C>>, Path(t): Path<String>) -> (StatusCode, Html<String>) {
    let Some(f) = find(&c.app, &t) else { return (StatusCode::NOT_FOUND, page("Not found", "<p>This invitation is not active.</p>")) };
    let mut b = format!("<p>{}</p>", esc(&f.intro).replace('\n', "<br>"));
    if !f.rules.is_empty() {
        b += &format!("<h2>Community rules</h2><div class=box>{}</div>", esc(&f.rules));
    }
    b += "<form method=post><label for=player>Minecraft Java username</label><input type=text id=player name=player required maxlength=16 pattern='[A-Za-z0-9_]{1,16}'>";
    if f.staff_open {
        b += "<label for=kind>Applying as</label><select id=kind name=kind><option value=member>Member<option value=staff>Staff</select>";
    }
    for (i, q) in f.questions.iter().enumerate() {
        b += &format!("<label for=q{i}>{}</label><textarea id=q{i} name=q{i} rows=3 maxlength=2000 required></textarea>", esc(q));
    }
    if !f.social_requirement.is_empty() {
        b += &format!("<label for=social>{} — your username there</label><input type=text id=social name=social maxlength=200 required>", esc(&f.social_requirement));
    }
    b += "<label><input type=checkbox name=rules value=yes required> I agree to the community rules</label><button>Send application</button></form>";
    (StatusCode::OK, page(&title(&c.app, &f), &b))
}

async fn submit(State(c): State<Arc<C>>, ConnectInfo(ip): ConnectInfo<SocketAddr>, Path(t): Path<String>, axum::Form(v): axum::Form<std::collections::HashMap<String, String>>) -> (StatusCode, Html<String>) {
    let Some(f) = find(&c.app, &t) else { return (StatusCode::NOT_FOUND, page("Not found", "<p>This invitation is not active.</p>")) };
    if !c.limit.lock().unwrap().hit(&ip.ip().to_string()) {
        return (StatusCode::TOO_MANY_REQUESTS, page("Please wait", "<p>Too many applications were sent from your network. Try again in an hour.</p>"));
    }
    let get = |k: &str| v.get(k).map(|s| s.trim().chars().filter(|c| !c.is_control() || *c == '\n').take(2000).collect::<String>()).unwrap_or_default();
    let player = get("player");
    if !valid_player_name(&player) || get("rules") != "yes" {
        return (StatusCode::BAD_REQUEST, page("Check your application", "<p>Enter a valid Minecraft username and accept the rules.</p>"));
    }
    let answers: Vec<_> = f.questions.iter().enumerate().map(|(i, q)| json!({"question": q, "answer": get(&format!("q{i}"))})).collect();
    let kind = if f.staff_open && get("kind") == "staff" { "staff" } else { "member" };
    if c.app.db.add_application(&f.server_id, &json!({"player": player, "kind": kind, "answers": answers, "social": get("social"), "social_verified": false})).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, page("Something went wrong", "<p>Your application was not saved. Try again later.</p>"));
    }
    c.app.event("smp_application", Some(&f.server_id), &format!("{player} applied to join"), if kind == "staff" { "Staff application" } else { "" });
    (StatusCode::OK, page("Application sent", "<p>Thanks! The server team will review it.</p>"))
}
