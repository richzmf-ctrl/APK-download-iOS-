use super::*;
use axum::extract::Path;
use axum::http::HeaderValue;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;

pub async fn info(State(api): S, a: Auth, Path(id): Path<String>) -> Res {
    let s = api.app.server(&id)?;
    let s2 = s.clone();
    let (dims, meta) = tokio::task::spawn_blocking(move || (s2.world.info(), s2.world.meta())).await?;
    Ok(Json(json!({
        "dimensions": dims, "world": meta, "tile_size": 512, "max_zoom": zmf_worldvision::MAX_ZOOM, "enabled": s.cfg().map.enabled,
        "unknown_blocks": s.world.registry.unknown(), "can_track": a.0.role >= s.cfg().map.tracking_min_role,
    })))
}
/// Re-check the files the server has already saved. Does not force a world save.
pub async fn refresh(State(api): S, _a: Auth, Path(id): Path<String>) -> Res {
    api.app.server(&id)?.scan_now.store(true, Ordering::Relaxed);
    ok()
}
fn image(b: Option<Vec<u8>>, kind: &'static str) -> Res<Response> {
    let b = b.ok_or(Error(StatusCode::NOT_FOUND, "nothing generated here".into()))?;
    Ok(([(header::CONTENT_TYPE, HeaderValue::from_static(kind)), (header::CACHE_CONTROL, HeaderValue::from_static("no-store"))], b).into_response())
}
pub async fn tile(State(api): S, _a: Auth, Path((id, dim, zoom, x, z)): Path<(String, String, u32, i32, i32)>) -> Res<Response> {
    let s = api.app.server(&id)?;
    image(tokio::task::spawn_blocking(move || s.world.tile(&dim, zoom, x, z)).await??, "image/png")
}
pub async fn mesh(State(api): S, _a: Auth, Path((id, dim, lod, x, z)): Path<(String, String, u32, i32, i32)>) -> Res<Response> {
    let s = api.app.server(&id)?;
    image(tokio::task::spawn_blocking(move || s.world.mesh(&dim, lod, x, z)).await??, "application/octet-stream")
}
/// Equirectangular PNG; the projection parameters are in response headers.
pub async fn globe(State(api): S, _a: Auth, Path((id, dim)): Path<(String, String)>) -> Res<Response> {
    let s = api.app.server(&id)?;
    let (i, png) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> { Ok((s.world.globe_info(&dim)?, s.world.globe(&dim, 2048)?)) }).await??;
    let mut r = image(Some(png), "image/png")?;
    for (k, v) in [("x-center-x", i.center_x), ("x-center-z", i.center_z), ("x-blocks-per-degree", i.blocks_per_degree)] {
        r.headers_mut().insert(k, HeaderValue::from_str(&v.to_string())?);
    }
    Ok(r)
}

#[derive(Serialize, Deserialize)]
pub struct Waypoint {
    id: String,
    name: String,
    x: f64,
    y: f64,
    z: f64,
    dimension: String,
    #[serde(default)]
    color: String,
}
pub async fn waypoints(State(api): S, _a: Auth, Path(id): Path<String>) -> Res {
    Ok(Json(json!(api.app.db.get::<Vec<Waypoint>>("waypoints", &id).unwrap_or_default())))
}
pub async fn set_waypoints(State(api): S, a: Auth, Path(id): Path<String>, Json(w): Json<Vec<Waypoint>>) -> Res {
    a.need(Role::Moderator)?;
    api.app.server(&id)?;
    if w.len() > 500 || w.iter().any(|w| w.name.len() > 100) {
        return Err(anyhow::anyhow!("too many or too long waypoints").into());
    }
    api.app.db.put("waypoints", &id, &w)?;
    ok()
}
