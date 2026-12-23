//! WorldVision Streaming V1: keeps map tiles in step with the world files the servers save.
use crate::app::App;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zmf_protocol::{Role, ServerState};

/// One low-duty worker for all servers. It never asks a server to save.
pub fn run(app: Arc<App>) {
    let mut last_scan: HashMap<String, Instant> = HashMap::new();
    let mut last_trim = Instant::now();
    while !app.shutting_down.load(Ordering::Relaxed) {
        let mut worked = false;
        for s in app.list() {
            let c = s.cfg();
            if !c.map.enabled || c.archived || s.state() == ServerState::Installing {
                continue;
            }
            let every = Duration::from_secs(c.map.region_scan_secs.clamp(2, 3600));
            let due = s.state() == ServerState::Running && last_scan.get(&s.id).is_none_or(|t| t.elapsed() >= every);
            if s.scan_now.swap(false, Ordering::Relaxed) || due {
                last_scan.insert(s.id.clone(), Instant::now());
                s.world.scan();
            }
            let t = Instant::now();
            match s.world.render_next() {
                Some(Ok(ch)) => {
                    worked = true;
                    if ch.chunks > 0 {
                        app.push(Role::Readonly, json!({"type": "map", "server_id": s.id, "tile": ch}));
                    }
                }
                Some(Err(e)) => tracing::debug!("map of {}: {e:#}", s.id),
                None => {}
            }
            // Yield to gameplay: at most ~50% of one core, far less while anything is struggling.
            let busy = app.host.stats().cpu_percent > 85.0 || app.list().iter().any(|s| s.rt.lock().unwrap().mspt.is_some_and(|m| m > 45.0));
            std::thread::sleep((t.elapsed() * if busy { 8 } else { 1 }).min(Duration::from_secs(10)));
        }
        if last_trim.elapsed() > Duration::from_secs(600) {
            last_trim = Instant::now();
            for s in app.list() {
                s.world.trim_cache(s.cfg().map.cache_limit_mb << 20);
            }
        }
        if !worked {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
