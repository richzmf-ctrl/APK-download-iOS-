//! HTTPS management API (`/api/v1`). Every route except `/info` and `/pair` needs a bearer
//! token, and every handler states the lowest role it accepts.
mod content;
mod engine;
mod files;
mod map;
mod players;
mod servers;
mod ws;

use crate::app::App;
use crate::db::Principal;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Request, State};
use axum::http::{header, request::Parts, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zmf_protocol::Role;
use zmf_security::RateLimiter;

pub struct Api {
    pub app: Arc<App>,
    /// Failed or anonymous attempts per address.
    pub guard: Mutex<RateLimiter>,
    requests: Mutex<RateLimiter>,
}
pub type S = State<Arc<Api>>;

pub struct Error(pub StatusCode, pub String);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}
impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        let e = e.into();
        let m = format!("{e:#}");
        let code = if m.contains("not found") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
        Error(code, m)
    }
}
pub type Res<T = Json<Value>> = Result<T, Error>;
pub fn ok() -> Res {
    Ok(Json(json!({"ok": true})))
}

/// The authenticated caller.
pub struct Auth(pub Principal);
impl Auth {
    pub fn need(&self, r: Role) -> Result<(), Error> {
        if self.0.role >= r {
            return Ok(());
        }
        Err(Error(StatusCode::FORBIDDEN, format!("this action needs the {} role", json!(r).as_str().unwrap())))
    }
}
impl<T: Send + Sync> FromRequestParts<T> for Auth {
    type Rejection = Error;
    async fn from_request_parts(p: &mut Parts, _: &T) -> Result<Self, Error> {
        p.extensions.get::<Principal>().cloned().map(Auth).ok_or(Error(StatusCode::UNAUTHORIZED, "sign in first".into()))
    }
}

async fn authenticate(State(api): S, ConnectInfo(ip): ConnectInfo<SocketAddr>, mut req: Request, next: Next) -> Response {
    let ip = ip.ip().to_string();
    let deny = |c, m: &str| Error(c, m.into()).into_response();
    if !api.requests.lock().unwrap().hit(&ip) {
        return deny(StatusCode::TOO_MANY_REQUESTS, "too many requests");
    }
    if api.guard.lock().unwrap().blocked(&ip) {
        return deny(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts. Try again in ten minutes");
    }
    let token = req.headers().get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()).and_then(|h| h.strip_prefix("Bearer "));
    let Some(p) = token.and_then(|t| api.app.db.auth(t)) else {
        if token.is_some() {
            api.guard.lock().unwrap().hit(&ip);
        }
        return deny(StatusCode::UNAUTHORIZED, "this device is not paired, or its access was revoked");
    };
    req.extensions_mut().insert(p.clone());
    let change = req.method() != Method::GET && req.method() != Method::HEAD;
    let action = format!("{} {}", req.method(), req.uri().path().trim_start_matches("/api/v1"));
    let res = next.run(req).await;
    if change {
        api.app.db.audit(&p.name, json!(p.role).as_str().unwrap(), &action, res.status().as_u16(), &ip);
    }
    res
}

pub fn router(app: Arc<App>) -> Router {
    let api = Arc::new(Api { app, guard: Mutex::new(RateLimiter::new(8, Duration::from_secs(600))), requests: Mutex::new(RateLimiter::new(3000, Duration::from_secs(60))) });
    let big = Router::new()
        .route("/servers/{id}/files/content", get(files::read).put(files::write))
        .route("/servers/{id}/world", get(files::export_world).post(files::import_world))
        .route("/modpacks/import", post(content::import_pack))
        .layer(DefaultBodyLimit::disable());
    let protected = Router::new()
        .route("/me", get(engine::me))
        .route("/status", get(engine::status))
        .route("/events", get(engine::events))
        .route("/audit", get(engine::audit))
        .route("/settings", get(engine::settings).put(engine::set_settings))
        .route("/devices", get(engine::devices))
        .route("/devices/{id}", delete(engine::revoke))
        .route("/pairing-codes", post(engine::pairing_code))
        .route("/software", get(engine::software))
        .route("/versions", get(engine::versions))
        .route("/loaders", get(engine::loaders))
        .route("/external", get(engine::externals).post(engine::add_external))
        .route("/external/{id}", get(engine::external_status).delete(engine::del_external))
        .route("/external/{id}/command", post(engine::external_command))
        .route("/external/{id}/power", post(engine::external_power))
        .route("/servers", get(servers::list).post(servers::create))
        .route("/servers/{id}", get(servers::get).patch(servers::patch).delete(servers::remove))
        .route("/servers/{id}/action", post(servers::action))
        .route("/servers/{id}/update", post(servers::update))
        .route("/servers/{id}/duplicate", post(servers::duplicate))
        .route("/servers/{id}/command", post(servers::command))
        .route("/servers/{id}/console", get(servers::console))
        .route("/servers/{id}/metrics", get(servers::metrics))
        .route("/servers/{id}/properties", get(servers::properties).put(servers::set_properties))
        .route("/servers/{id}/icon", get(servers::icon).put(servers::set_icon))
        .route("/servers/{id}/network", get(servers::network))
        .route("/servers/{id}/network/check", post(servers::network_check))
        .route("/servers/{id}/backups", get(servers::backups).post(servers::make_backup))
        .route("/servers/{id}/backups/{b}", get(servers::download_backup).delete(servers::delete_backup))
        .route("/servers/{id}/backups/{b}/restore", post(servers::restore))
        .route("/servers/{id}/backups/{b}/verify", post(servers::verify))
        .route("/servers/{id}/files", get(files::list).delete(files::remove))
        .route("/servers/{id}/files/op", post(files::op))
        .route("/servers/{id}/files/nbt", get(files::nbt))
        .route("/servers/{id}/players", get(players::list))
        .route("/servers/{id}/players/action", post(players::action))
        .route("/servers/{id}/players/{uuid}", get(players::detail))
        .route("/servers/{id}/positions", get(players::positions))
        .route("/heads/{uuid}", get(players::head))
        .route("/servers/{id}/form", get(players::form).put(players::set_form))
        .route("/servers/{id}/applications", get(players::applications))
        .route("/servers/{id}/applications/{a}", post(players::decide))
        .route("/servers/{id}/map", get(map::info))
        .route("/servers/{id}/map/refresh", post(map::refresh))
        .route("/servers/{id}/map/{dim}/tile/{zoom}/{x}/{z}", get(map::tile))
        .route("/servers/{id}/map/{dim}/mesh/{lod}/{x}/{z}", get(map::mesh))
        .route("/servers/{id}/map/{dim}/globe", get(map::globe))
        .route("/servers/{id}/waypoints", get(map::waypoints).put(map::set_waypoints))
        .route("/content/search", get(content::search))
        .route("/content/releases", get(content::releases))
        .route("/content/modpack", post(content::remote_pack))
        .route("/servers/{id}/content", get(content::installed).post(content::install))
        .route("/servers/{id}/content/file", put(content::toggle).delete(content::uninstall))
        .route("/servers/{id}/content/updates", get(content::updates))
        .route("/ws", get(ws::upgrade))
        .merge(big)
        .route_layer(axum::middleware::from_fn_with_state(api.clone(), authenticate));
    let public = Router::new().route("/info", get(engine::info)).route("/pair", post(engine::pair));
    Router::new()
        .nest("/api/v1", public.merge(protected))
        .layer(tower_http::compression::CompressionLayer::new())
        .with_state(api)
}
