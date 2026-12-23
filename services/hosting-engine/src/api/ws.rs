//! One WebSocket per device streams console lines, status, metrics, positions and events.
use super::*;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use tokio::sync::broadcast::error::RecvError;

pub async fn upgrade(State(api): S, a: Auth, ws: WebSocketUpgrade, headers: axum::http::HeaderMap) -> Response {
    let token = headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()).and_then(|h| h.strip_prefix("Bearer ")).unwrap_or("").to_string();
    ws.max_message_size(4096).on_upgrade(move |s| run(api, a.0, token, s))
}

async fn run(api: Arc<Api>, who: Principal, token: String, mut ws: WebSocket) {
    let mut rx = api.app.bus.subscribe();
    let mut beat = tokio::time::interval(Duration::from_secs(20));
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                Ok(p) if who.role >= p.min => {
                    if ws.send(Message::Text(p.body.to_string().into())).await.is_err() { return }
                }
                Ok(_) => {}
                // A slow client missed messages: tell it to reload instead of showing gaps as fact.
                Err(RecvError::Lagged(_)) => {
                    if ws.send(Message::Text(r#"{"type":"resync"}"#.into())).await.is_err() { return }
                }
                Err(RecvError::Closed) => return,
            },
            m = ws.recv() => match m {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            _ = beat.tick() => {
                // Revoked or expired sessions lose their stream too.
                if api.app.db.auth(&token).is_none() {
                    ws.send(Message::Close(None)).await.ok();
                    return;
                }
                if ws.send(Message::Ping(Default::default())).await.is_err() { return }
            }
        }
    }
}
