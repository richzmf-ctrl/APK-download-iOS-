//! One Minecraft server: its Java process, console and live state.
use crate::app::App;
use crate::props;
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc, watch};
use zmf_playertracking as tracking;
use zmf_protocol::*;
use zmf_versions::at_least;
use zmf_worldvision::World;

const CONSOLE_LINES: usize = 3000;

#[derive(Clone, Serialize)]
pub struct Line {
    pub n: u64,
    pub time: i64,
    pub level: String,
    pub text: String,
}

#[derive(Clone, Default)]
pub struct Online {
    pub uuid: Option<String>,
    pub since: i64,
    pos: Option<[f64; 3]>,
    yaw: Option<f32>,
    pub live: Option<PlayerPosition>,
}

pub struct Runtime {
    pub state: ServerState,
    pub pid: Option<u32>,
    pub started: Option<Instant>,
    pub players: BTreeMap<String, Online>,
    uuids: BTreeMap<String, String>,
    pub metrics: VecDeque<Metrics>,
    pub progress: Option<(String, Option<f32>)>,
    pub error: Option<String>,
    pub mspt: Option<f32>,
    pub tps: Option<f32>,
    pub disk_mb: Option<u64>,
    stdin: Option<mpsc::Sender<String>>,
    stop_requested: bool,
    saw_stopping: bool,
    crashes: Vec<Instant>,
    /// Answers to the engine's own queries are kept out of the console until then.
    quiet_until: Option<Instant>,
    /// A person asked something the engine also asks; its own queries pause so the answer is shown.
    asked: Option<Instant>,
    exited: Option<watch::Receiver<bool>>,
}

pub struct Server {
    pub id: String,
    pub root: PathBuf,
    pub cfg: RwLock<ServerConfig>,
    pub rt: Mutex<Runtime>,
    pub world: Arc<World>,
    /// Held by operations that change files (install, backup, restore, import, delete).
    pub op: Arc<tokio::sync::Mutex<()>>,
    pub console: Mutex<VecDeque<Line>>,
    counter: std::sync::atomic::AtomicU64,
    pub lines: broadcast::Sender<Arc<str>>,
    pub scan_now: std::sync::atomic::AtomicBool,
}

impl Server {
    pub fn new(root: PathBuf, cfg: ServerConfig, state: ServerState) -> Self {
        let dir = root.join("server");
        std::fs::create_dir_all(&dir).ok();
        let level = props::read(&dir).get("level-name").cloned().unwrap_or_else(|| "world".into());
        Self {
            id: cfg.id.clone(),
            world: Arc::new(World::new(dir, &level, root.join("map-cache"))),
            root,
            cfg: RwLock::new(cfg),
            rt: Mutex::new(Runtime {
                state, pid: None, started: None, players: Default::default(), uuids: Default::default(), metrics: Default::default(), progress: None, error: None, mspt: None, tps: None,
                disk_mb: None, stdin: None, stop_requested: false, saw_stopping: false, crashes: vec![], quiet_until: None, asked: None, exited: None,
            }),
            op: Default::default(),
            console: Default::default(),
            counter: Default::default(),
            lines: broadcast::channel(512).0,
            scan_now: true.into(),
        }
    }
    pub fn dir(&self) -> PathBuf {
        self.root.join("server")
    }
    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn cfg(&self) -> ServerConfig {
        self.cfg.read().unwrap().clone()
    }
    pub fn name(&self) -> String {
        self.cfg.read().unwrap().name.clone()
    }
    pub fn state(&self) -> ServerState {
        self.rt.lock().unwrap().state
    }
    pub fn level_name(&self) -> String {
        props::read(&self.dir()).get("level-name").cloned().unwrap_or_else(|| "world".into())
    }

    pub fn set_state(&self, app: &App, s: ServerState) {
        self.rt.lock().unwrap().state = s;
        app.push(Role::Readonly, json!({"type": "status", "server_id": self.id, "state": s}));
    }

    pub fn progress(self: &Arc<Self>, app: &Arc<App>) -> zmf_versions::Progress {
        let (s, app) = (self.clone(), app.clone());
        Arc::new(move |m: &str, f: Option<f32>| {
            s.rt.lock().unwrap().progress = Some((m.to_string(), f));
            app.push(Role::Readonly, json!({"type": "progress", "server_id": s.id, "message": m, "fraction": f}));
            if f.is_none() {
                s.log(&app, "INFO", format!("[ZMF] {m}"));
            }
        })
    }

    pub fn log(&self, app: &App, level: &str, text: String) {
        let l = Line { n: self.counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1, time: chrono::Utc::now().timestamp_millis(), level: level.into(), text };
        app.push(Role::Moderator, json!({"type": "console", "server_id": self.id, "line": l}));
        let mut c = self.console.lock().unwrap();
        if c.len() >= CONSOLE_LINES {
            c.pop_front();
        }
        c.push_back(l);
    }

    /// Write one validated line to the server's console.
    pub async fn send(&self, cmd: &str) -> Result<()> {
        let cmd = zmf_security::sanitize_command(cmd)?;
        let tx = self.rt.lock().unwrap().stdin.clone().context("the server is not running")?;
        tx.send(cmd).await.map_err(|_| anyhow::anyhow!("the server console is closed"))
    }

    /// Send a command typed by a person, and let its answer reach the console.
    pub async fn send_typed(&self, cmd: &str) -> Result<()> {
        let c = cmd.trim().trim_start_matches('/');
        if ["data ", "minecraft:data ", "tick ", "tps", "execute "].iter().any(|p| c.starts_with(p)) {
            let mut rt = self.rt.lock().unwrap();
            rt.quiet_until = None;
            rt.asked = Some(Instant::now());
        }
        self.send(cmd).await
    }

    /// Send commands whose answers belong to the engine, not the console.
    async fn query(&self, cmds: &[String]) {
        // A server that is busy generating terrain can take many seconds to answer.
        self.rt.lock().unwrap().quiet_until = Some(Instant::now() + Duration::from_secs(30));
        for c in cmds {
            if self.send(c).await.is_err() {
                break;
            }
        }
    }

    /// Run `cmds` and wait until a console line contains one of `until`.
    pub async fn send_and_wait(&self, cmds: &[&str], until: &[&str], timeout: Duration) -> Result<()> {
        let mut rx = self.lines.subscribe();
        for c in cmds {
            self.send(c).await?;
        }
        tokio::time::timeout(timeout, async {
            loop {
                match rx.recv().await {
                    Ok(l) if until.iter().any(|u| l.contains(u)) => return Ok(()),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => bail!("the server stopped"),
                }
            }
        })
        .await
        .context("the server did not answer in time")?
    }

    pub fn command_line(cfg: &ServerConfig) -> Result<Vec<String>> {
        let r = &cfg.resources;
        zmf_security::validate_jvm_args(&r.extra_jvm_args)?;
        let mut a = vec![format!("-Xms{}M", r.min_heap_mb.min(r.max_heap_mb)), format!("-Xmx{}M", r.max_heap_mb)];
        if r.cpu_limit > 0 {
            a.push(format!("-XX:ActiveProcessorCount={}", r.cpu_limit));
        }
        a.extend(["-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8", "-Dterminal.ansi=false"].map(String::from));
        a.extend(cfg.launch_jvm_args.clone());
        a.extend(r.extra_jvm_args.clone());
        match cfg.launch.as_ref().context("the server software is not installed")? {
            LaunchTarget::Jar(j) => a.extend(["-jar".into(), j.clone()]),
            LaunchTarget::ArgsFile(f) => a.push(format!("@{f}")),
        }
        a.push("nogui".into());
        Ok(a)
    }

    /// Launch the process. Limits and ports are checked by the caller.
    pub async fn spawn(self: &Arc<Self>, app: &Arc<App>, java: PathBuf) -> Result<()> {
        let cfg = self.cfg();
        let dir = self.dir();
        let mut fixed = BTreeMap::from([("server-port".to_string(), cfg.port.to_string()), ("enable-rcon".into(), "false".into())]);
        props::for_version(&cfg.mc_version, &mut fixed);
        props::write(&dir, &fixed)?;
        let args = Self::command_line(&cfg)?;
        let mut cmd = tokio::process::Command::new(java);
        cmd.args(&args).current_dir(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const NO_WINDOW: u32 = 0x0800_0000;
            let priority = match cfg.resources.cpu_priority.as_str() {
                "low" => 0x4000,
                "high" => 0x8000,
                _ => 0x20,
            };
            cmd.creation_flags(NO_WINDOW | priority);
        }
        // Own process group, so Ctrl+C on the engine reaches servers only as a clean "stop".
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().context("starting Java")?;
        let pid = child.id();
        let (tx, mut rx) = mpsc::channel::<String>(256);
        let (etx, erx) = watch::channel(false);
        {
            let mut rt = self.rt.lock().unwrap();
            rt.pid = pid;
            rt.started = Some(Instant::now());
            rt.players.clear();
            rt.uuids.clear();
            rt.stdin = Some(tx);
            rt.stop_requested = false;
            rt.saw_stopping = false;
            rt.error = None;
            rt.progress = None;
            (rt.mspt, rt.tps) = (None, None);
            rt.exited = Some(erx);
        }
        app.db.put("pid", &self.id, &json!({"pid": pid})).ok();
        self.world.set_level(&self.level_name());
        self.set_state(app, ServerState::Starting);
        self.log(app, "INFO", format!("[ZMF] Starting {} {} on port {}", cfg.software.id(), cfg.mc_version, cfg.port));

        let mut stdin = child.stdin.take().unwrap();
        tokio::spawn(async move {
            while let Some(l) = rx.recv().await {
                if stdin.write_all(format!("{l}\n").as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let out = tokio::spawn(read_lines(self.clone(), app.clone(), child.stdout.take().unwrap()));
        let err = tokio::spawn(read_lines(self.clone(), app.clone(), child.stderr.take().unwrap()));
        let (s, a) = (self.clone(), app.clone());
        tokio::spawn(async move {
            let status = child.wait().await;
            tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(out, err) }).await.ok();
            let clean = status.as_ref().is_ok_and(|s| s.success());
            s.on_exit(&a, clean, status.map_or("unknown".into(), |s| s.to_string()));
            etx.send(true).ok();
        });
        tokio::spawn(poll_players(self.clone(), app.clone(), pid));
        Ok(())
    }

    fn on_exit(self: &Arc<Self>, app: &Arc<App>, clean: bool, status: String) {
        let (expected, was_ready) = {
            let mut rt = self.rt.lock().unwrap();
            rt.stdin = None;
            rt.pid = None;
            rt.started = None;
            rt.players.clear();
            (rt.mspt, rt.tps) = (None, None);
            // An operator may also stop the server from inside the game.
            (rt.stop_requested || (clean && rt.saw_stopping), rt.state == ServerState::Running)
        };
        app.db.del("pid", &self.id).ok();
        app.db.left(&self.id, None);
        self.scan_now.store(true, std::sync::atomic::Ordering::Relaxed);
        let name = self.name();
        if expected {
            if !self.rt.lock().unwrap().stop_requested {
                app.edit(self, |c| c.desired_running = false).ok();
            }
            self.log(app, "INFO", "[ZMF] Server stopped".into());
            self.set_state(app, ServerState::Stopped);
            app.event("server_offline", Some(&self.id), &format!("{name} is offline"), "The server stopped normally.");
            return;
        }
        let recent = {
            let mut rt = self.rt.lock().unwrap();
            rt.crashes.retain(|t| t.elapsed() < Duration::from_secs(600));
            rt.crashes.push(Instant::now());
            rt.error = Some(format!("The server process ended unexpectedly ({status})"));
            rt.crashes.len()
        };
        self.log(app, "ERROR", format!("[ZMF] Server process ended unexpectedly ({status})"));
        self.set_state(app, ServerState::Crashed);
        let retry = was_ready && self.cfg.read().unwrap().automation.restart_on_crash && recent <= 3;
        app.event("server_crash", Some(&self.id), &format!("{name} crashed"), if retry { "It will be restarted in 10 seconds." } else { "Automatic restart is off, or the server keeps failing. Check the console." });
        if retry {
            let (s, a) = (self.clone(), app.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(10)).await;
                if s.state() == ServerState::Crashed {
                    if let Err(e) = a.start(&s).await {
                        s.log(&a, "ERROR", format!("[ZMF] Restart failed: {e:#}"));
                    }
                }
            });
        }
    }

    /// Ask the server to save and exit. Errors if it is still running after `timeout`.
    pub async fn stop(&self, app: &App, timeout: Duration) -> Result<()> {
        let mut rx = {
            let mut rt = self.rt.lock().unwrap();
            if !rt.state.active() {
                return Ok(());
            }
            rt.stop_requested = true;
            rt.exited.clone().context("the server is not running")?
        };
        self.set_state(app, ServerState::Stopping);
        self.send("stop").await.ok();
        tokio::time::timeout(timeout, rx.wait_for(|e| *e)).await.context("the server is still shutting down. Wait, or use emergency termination")?.ok();
        Ok(())
    }

    /// Emergency termination: unsaved changes are lost.
    pub async fn kill(&self) -> Result<()> {
        let (pid, mut rx) = {
            let mut rt = self.rt.lock().unwrap();
            rt.stop_requested = true;
            (rt.pid.context("the server is not running")?, rt.exited.clone().context("the server is not running")?)
        };
        crate::host::kill_pid(pid);
        tokio::time::timeout(Duration::from_secs(15), rx.wait_for(|e| *e)).await.context("the process did not end")?.ok();
        Ok(())
    }

    fn on_line(self: &Arc<Self>, app: &Arc<App>, raw: &str) {
        let line = strip_codes(raw);
        if line.trim().is_empty() {
            return;
        }
        let (level, msg) = split_line(&line);
        if self.consume_answer(app, msg) {
            return;
        }
        self.log(app, level, line.clone());
        self.lines.send(line.as_str().into()).ok();
        static RE: OnceLock<[Regex; 4]> = OnceLock::new();
        let [done, join, leave, uuid] = RE.get_or_init(|| {
            [
                Regex::new(r"^Done \([\d.,]+\s?m?s\)!").unwrap(),
                Regex::new(r"^([A-Za-z0-9_]{1,16}) (?:\(formerly known as \w+\) )?joined the game$").unwrap(),
                Regex::new(r"^([A-Za-z0-9_]{1,16}) left the game$").unwrap(),
                Regex::new(r"^UUID of player ([A-Za-z0-9_]{1,16}) is ([0-9a-fA-F-]{36})$").unwrap(),
            ]
        });
        if let Some(c) = uuid.captures(msg) {
            self.rt.lock().unwrap().uuids.insert(c[1].into(), c[2].to_lowercase());
        } else if let Some(c) = join.captures(msg) {
            let name = c[1].to_string();
            let cached = self.cached_uuid(&name);
            let u = {
                let mut rt = self.rt.lock().unwrap();
                let u = rt.uuids.get(&name).cloned().or(cached);
                rt.players.insert(name.clone(), Online { uuid: u.clone(), since: crate::db::now(), ..Default::default() });
                u
            };
            app.db.joined(&self.id, &name, u.as_deref());
            self.push_players(app);
            app.event("player_join", Some(&self.id), &format!("{name} joined {}", self.name()), "");
        } else if let Some(c) = leave.captures(msg) {
            self.rt.lock().unwrap().players.remove(&c[1]);
            app.db.left(&self.id, Some(&c[1]));
            self.push_players(app);
            app.event("player_leave", Some(&self.id), &format!("{} left {}", &c[1], self.name()), "");
        } else if msg.starts_with("Stopping the server") || msg.starts_with("Stopping server") {
            let mut rt = self.rt.lock().unwrap();
            rt.saw_stopping = true;
            if rt.state == ServerState::Running {
                drop(rt);
                self.set_state(app, ServerState::Stopping);
            }
        } else if done.is_match(msg) && self.state() == ServerState::Starting {
            self.set_state(app, ServerState::Running);
            app.event("server_online", Some(&self.id), &format!("{} is online", self.name()), "Players can join now.");
            let (s, a) = (self.clone(), app.clone());
            tokio::spawn(async move {
                for c in s.cfg().first_run_commands {
                    if let Err(e) = s.send(&c).await {
                        s.log(&a, "WARN", format!("[ZMF] {c}: {e:#}"));
                        return;
                    }
                }
                a.edit(&s, |c| c.first_run_commands.clear()).ok();
            });
        }
    }

    /// Not every version logs a player's id; the server's own user cache has it too.
    fn cached_uuid(&self, name: &str) -> Option<String> {
        tracking::known_names(&self.dir()).into_iter().find(|(_, n)| n == name).map(|(u, _)| u)
    }

    pub fn push_players(&self, app: &App) {
        let names: Vec<Value> = self.rt.lock().unwrap().players.iter().map(|(n, o)| json!({"name": n, "uuid": o.uuid, "since": o.since})).collect();
        app.push(Role::Readonly, json!({"type": "players", "server_id": self.id, "players": names}));
    }

    /// Take answers to engine queries out of the log. Returns true if the line was one.
    fn consume_answer(&self, app: &App, msg: &str) -> bool {
        static RE: OnceLock<[Regex; 3]> = OnceLock::new();
        let [mspt, tps, noise] = RE.get_or_init(|| {
            [
                Regex::new(r"^Average time per tick: ([\d.]+)\s?ms").unwrap(),
                Regex::new(r"^TPS from last 1m, 5m, 15m: \*?([\d.]+)").unwrap(),
                Regex::new(r"^(The game is |Target tick rate: |Percentiles: P50|No entity was found$|Found no elements matching)").unwrap(),
            ]
        });
        let mut rt = self.rt.lock().unwrap();
        if rt.quiet_until.is_none_or(|t| t < Instant::now()) {
            return false;
        }
        if let Some(c) = mspt.captures(msg) {
            let v: Option<f32> = c[1].parse().ok();
            rt.mspt = v;
            // The server cannot tick faster than 20/s, and falls behind once a tick exceeds 50 ms.
            rt.tps = v.map(|v| (1000.0 / v.max(0.001)).min(20.0));
            return true;
        }
        if let Some(c) = tps.captures(msg) {
            rt.tps = c[1].parse().ok();
            return true;
        }
        if noise.is_match(msg) {
            return true;
        }
        let Some(r) = tracking::parse_reply(msg) else { return false };
        match r {
            tracking::Reply::Pos(n, p) => {
                if let Some(o) = rt.players.get_mut(&n) {
                    o.pos = Some(p);
                }
            }
            tracking::Reply::Rotation(n, r) => {
                if let Some(o) = rt.players.get_mut(&n) {
                    o.yaw = Some(r[0]);
                }
            }
            tracking::Reply::Dimension(n, d) => {
                let Some(o) = rt.players.get_mut(&n) else { return true };
                let Some([x, y, z]) = o.pos.take() else { return true };
                if o.uuid.is_none() {
                    o.uuid = self.cached_uuid(&n);
                }
                let p = PlayerPosition { name: n, uuid: o.uuid.clone(), x, y, z, yaw: o.yaw, dimension: d, online: true, updated: chrono::Utc::now().timestamp_millis(), accuracy: "live".into() };
                o.live = Some(p.clone());
                drop(rt);
                let m = self.cfg.read().unwrap().map.clone();
                if !m.hidden_players.iter().any(|h| h.eq_ignore_ascii_case(&p.name)) {
                    app.push(m.tracking_min_role, json!({"type": "position", "server_id": self.id, "player": p}));
                }
            }
        }
        true
    }

    /// Live positions of online players plus last-saved positions of everyone else.
    pub fn positions(&self) -> Vec<PlayerPosition> {
        let hidden = self.cfg.read().unwrap().map.hidden_players.clone();
        let online = self.rt.lock().unwrap().players.clone();
        let names = tracking::known_names(&self.dir());
        let mut out: Vec<PlayerPosition> = online.values().filter_map(|o| o.live.clone()).collect();
        for s in tracking::last_saved(&self.world.world_dir()) {
            let name = names.get(&s.uuid).cloned().unwrap_or_else(|| s.uuid[..8].to_string());
            if out.iter().any(|p| p.name == name) {
                continue;
            }
            out.push(PlayerPosition { online: online.contains_key(&name), name, uuid: Some(s.uuid), x: s.pos[0], y: s.pos[1], z: s.pos[2], yaw: s.yaw, dimension: s.dimension, updated: s.saved, accuracy: "last_saved".into() });
        }
        out.retain(|p| !hidden.iter().any(|h| h.eq_ignore_ascii_case(&p.name)));
        out
    }
}

/// Minecraft's log prefix comes in several styles; return the level and the message.
fn split_line(l: &str) -> (&'static str, &str) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^\[[^\]]*\d\d:\d\d:\d\d[^\]]*\](?: \[[^\]]*\])*: ?").unwrap());
    let Some(m) = re.find(l) else {
        return (if l.starts_with("\tat ") || l.contains("Exception") { "ERROR" } else { "INFO" }, l);
    };
    let head = m.as_str();
    let level = if head.contains("ERROR]") || head.contains("FATAL]") { "ERROR" } else if head.contains("WARN]") { "WARN" } else if head.contains("DEBUG]") { "DEBUG" } else { "INFO" };
    // 26.x marks announcements and command output this way; what players type is never marked so.
    let msg = &l[m.end()..];
    (level, msg.strip_prefix("System chat: ").unwrap_or(msg))
}

/// Remove ANSI escapes, § colour codes and control characters.
fn strip_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' if it.peek() == Some(&'[') => {
                it.next();
                while it.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
            }
            '§' => {
                it.next();
            }
            '\t' => out.push(c),
            // A prompt ("> \r") may precede the text.
            '\r' => out.clear(),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

async fn read_lines(s: Arc<Server>, app: Arc<App>, r: impl AsyncRead + Unpin) {
    let mut r = BufReader::new(r);
    let mut buf = vec![];
    while let Ok(n) = r.read_until(b'\n', &mut buf).await {
        if n == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&buf);
        s.on_line(&app, text.trim_end_matches(['\r', '\n']));
        buf.clear();
    }
}

/// Position samples and tick timing for one process lifetime.
async fn poll_players(s: Arc<Server>, _app: Arc<App>, pid: Option<u32>) {
    let mut last_tick = Instant::now() - Duration::from_secs(60);
    loop {
        let (secs, enabled) = {
            let m = &s.cfg.read().unwrap().map;
            (m.player_poll_secs.clamp(1, 60), m.enabled)
        };
        tokio::time::sleep(Duration::from_secs(secs)).await;
        let (names, ready) = {
            let rt = s.rt.lock().unwrap();
            if rt.pid != pid || rt.pid.is_none() {
                return;
            }
            (rt.players.keys().cloned().collect::<Vec<_>>(), rt.state == ServerState::Running && rt.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(5)))
        };
        if !ready {
            continue;
        }
        let cfg = s.cfg();
        let mut cmds: Vec<String> = vec![];
        // `data get` was added in 1.13. Earlier versions have no harmless equivalent.
        if enabled && at_least(&cfg.mc_version, "1.13") {
            cmds.extend(names.iter().flat_map(|n| tracking::queries(n)));
        }
        if last_tick.elapsed() > Duration::from_secs(30) {
            last_tick = Instant::now();
            if at_least(&cfg.mc_version, "1.20.3") {
                cmds.push("tick query".into());
            } else if matches!(cfg.software, Software::Paper | Software::Purpur | Software::Spigot) {
                cmds.push("tps".into());
            }
        }
        if !cmds.is_empty() {
            s.query(&cmds).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn log_styles() {
        assert_eq!(split_line("[12:00:01] [Server thread/INFO]: Steve joined the game"), ("INFO", "Steve joined the game"));
        assert_eq!(split_line("[02:07:00] [Server thread/INFO]: System chat: Steve joined the game"), ("INFO", "Steve joined the game"));
        assert_eq!(split_line("[02:07:00] [Server thread/INFO]: <Eve> System chat: Steve joined the game").1, "<Eve> System chat: Steve joined the game");
        assert_eq!(split_line("[12:00:01 WARN]: Can't keep up!"), ("WARN", "Can't keep up!"));
        assert_eq!(split_line("[23Dec2026 12:00:01.123] [Server thread/ERROR] [net.minecraft.server/]: boom"), ("ERROR", "boom"));
        assert_eq!(split_line("[12:00:01] [Server thread/INFO] [minecraft/DedicatedServer]: Done (3.1s)! For help"), ("INFO", "Done (3.1s)! For help"));
        assert_eq!(strip_codes("> \r\u{1b}[32m§aHi\u{1b}[0m"), "Hi");
    }
}
