//! Engine state and server lifecycle rules (ZMF MultiServer Engine V1).
use crate::db::{now, Db};
use crate::host::{self, Host};
use crate::props;
use crate::server::Server;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use zmf_adapters as adapters;
use zmf_content::{Content, Installed};
use zmf_playertracking::Heads;
use zmf_protocol::*;
use zmf_versions::{at_least, cmp_versions, JavaManager, Versions};

/// Memory left for Windows and other programs, on top of every server's heap.
const RESERVE_MB: u64 = 1024;
const MIN_DISK_MB: u64 = 2048;
const STOP_WAIT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub engine_name: String,
    pub api_port: u16,
    /// Address the management API listens on.
    pub bind: String,
    /// Start the servers that were running before the engine or computer stopped.
    pub resume_servers: bool,
    /// Separate plain-HTTP listener that only serves SMP application forms.
    pub community_enabled: bool,
    pub community_port: u16,
    pub curseforge_key: String,
    pub user_agent: String,
    /// Event kinds the owner turned off.
    pub muted: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            engine_name: "ZMF Hosting Engine".into(),
            api_port: 8443,
            bind: "0.0.0.0".into(),
            resume_servers: true,
            community_enabled: false,
            community_port: 8765,
            curseforge_key: String::new(),
            user_agent: concat!("server-hosting-engine/", env!("CARGO_PKG_VERSION")).into(),
            muted: vec![],
        }
    }
}

#[derive(Clone)]
pub struct Push {
    pub min: Role,
    pub body: Arc<str>,
}

pub struct App {
    pub data: PathBuf,
    pub db: Db,
    pub ctx: adapters::Ctx,
    pub servers: RwLock<BTreeMap<String, Arc<Server>>>,
    pub bus: broadcast::Sender<Push>,
    pub settings: RwLock<Settings>,
    pub heads: Heads,
    pub host: Host,
    pub fingerprint: String,
    pub started: Instant,
    pub shutting_down: std::sync::atomic::AtomicBool,
    start_lock: tokio::sync::Mutex<()>,
    alerts: Mutex<BTreeMap<String, Instant>>,
}

impl App {
    pub fn open(data: &Path) -> Result<Arc<Self>> {
        for d in ["servers", "runtimes", "cache", "heads", "tmp", "trash", "tls"] {
            std::fs::create_dir_all(data.join(d))?;
        }
        for f in std::fs::read_dir(data.join("tmp"))?.flatten() {
            std::fs::remove_file(f.path()).ok();
        }
        let db = Db::open(&data.join("engine.db"))?;
        let settings: Settings = db.get("settings", "engine").unwrap_or_default();
        let versions = Versions::new(data.join("cache"), &settings.user_agent)?;
        let http = versions.http.clone();
        let ctx = adapters::Ctx { java: JavaManager::new(data.join("runtimes"), versions.clone()), versions };
        let fingerprint = crate::tls::ensure(&data.join("tls"))?;
        let mut servers = BTreeMap::new();
        for cfg in db.all::<ServerConfig>("server") {
            let state = if cfg.launch.is_some() { ServerState::Stopped } else { ServerState::InstallFailed };
            servers.insert(cfg.id.clone(), Arc::new(Server::new(data.join("servers").join(&cfg.id), cfg, state)));
        }
        Ok(Arc::new(Self {
            heads: Heads::new(http, data.join("heads")),
            data: data.into(),
            db,
            ctx,
            servers: RwLock::new(servers),
            bus: broadcast::channel(2048).0,
            settings: RwLock::new(settings),
            host: Host::new(),
            fingerprint,
            started: Instant::now(),
            shutting_down: false.into(),
            start_lock: Default::default(),
            alerts: Default::default(),
        }))
    }

    pub fn push(&self, min: Role, v: Value) {
        self.bus.send(Push { min, body: v.to_string().into() }).ok();
    }

    /// Record an event for later retrieval and push it to connected devices.
    pub fn event(&self, kind: &str, server: Option<&str>, title: &str, body: &str) {
        if self.settings.read().unwrap().muted.iter().any(|m| m == kind) {
            return;
        }
        match self.db.event(kind, server, title, body) {
            Ok(e) => self.push(Role::Readonly, json!({"type": "event", "event": e})),
            Err(e) => tracing::error!("storing event: {e:#}"),
        }
    }

    pub fn server(&self, id: &str) -> Result<Arc<Server>> {
        self.servers.read().unwrap().get(id).cloned().context("server not found")
    }
    pub fn list(&self) -> Vec<Arc<Server>> {
        let mut v: Vec<_> = self.servers.read().unwrap().values().cloned().collect();
        v.sort_by_key(|s| s.cfg.read().unwrap().created_at.clone());
        v
    }

    /// Change and persist a server's configuration.
    pub fn edit(&self, s: &Server, f: impl FnOnce(&mut ServerConfig)) -> Result<ServerConfig> {
        let c = {
            let mut c = s.cfg.write().unwrap();
            f(&mut c);
            c.clone()
        };
        self.db.put("server", &s.id, &c)?;
        self.push(Role::Readonly, json!({"type": "server_changed", "server_id": s.id}));
        Ok(c)
    }

    fn begin(&self, s: &Server) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        s.op.clone().try_lock_owned().ok().context("another operation is still running on this server")
    }
    fn need_stopped(&self, s: &Server) -> Result<()> {
        ensure!(!s.state().active(), "stop the server first");
        Ok(())
    }

    pub fn free_port(&self) -> Result<u16> {
        let used: Vec<u16> = self.list().iter().map(|s| s.cfg.read().unwrap().port).collect();
        (25565..25665).find(|p| !used.contains(p) && zmf_networking::port_free(*p)).context("no free port between 25565 and 25664")
    }

    // ---- creation ----

    pub async fn create(self: &Arc<Self>, req: CreateServer, pack: Option<PathBuf>) -> Result<Arc<Server>> {
        let name = req.name.trim().to_string();
        ensure!((1..=60).contains(&name.chars().count()) && !name.chars().any(|c| c.is_control()), "enter a name of up to 60 characters");
        ensure!(req.accept_eula, "you must accept the Minecraft EULA (https://aka.ms/MinecraftEULA) to host a server");
        ensure!((512..=65536).contains(&req.resources.max_heap_mb), "memory must be between 512 MB and 64 GB");
        zmf_security::validate_jvm_args(&req.resources.extra_jvm_args)?;
        let mut properties = req.properties.clone();
        props::validate(&properties)?;
        let port = if req.port == 0 { self.free_port()? } else { req.port };
        ensure!(port >= 1024, "use a port of 1024 or higher");
        if let Some(o) = self.list().iter().find(|s| s.cfg.read().unwrap().port == port) {
            bail!("port {port} already belongs to {}", o.name());
        }
        ensure!(host::disk(&self.data).1 > MIN_DISK_MB, "less than 2 GB of disk space is free");
        let offered = adapters::game_versions(&self.ctx, req.software, true).await?;
        ensure!(offered.iter().any(|v| v.id == req.mc_version), "{} is not available for Minecraft {}", req.software.id(), req.mc_version);
        let custom = req.software == Software::Custom;
        let launch = if custom {
            let j = req.custom_jar.clone().unwrap_or_else(|| "server.jar".into());
            ensure!(j.ends_with(".jar") && !j.contains("..") && !j.starts_with(['/', '\\', '-', '@']) && !j.contains(':'), "invalid JAR path");
            Some(LaunchTarget::Jar(j))
        } else {
            None
        };
        let java_major = match req.custom_java.filter(|_| custom) {
            Some(j) => j,
            None => self.ctx.versions.meta(&req.mc_version).await?.java_major,
        };
        for (k, v) in &req.gamerules {
            ensure!(k.bytes().all(|b| b.is_ascii_alphanumeric() || b"_:".contains(&b)) && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'), "invalid game rule");
        }
        let mut first: Vec<String> = req.gamerules.iter().map(|(k, v)| format!("gamerule {} {v}", props::gamerule_name(&req.mc_version, k))).collect();
        first.extend(req.world_border.filter(|b| *b > 0).map(|b| format!("worldborder set {b}")));
        let id = uuid::Uuid::new_v4().to_string();
        let cfg = ServerConfig {
            id: id.clone(), name, description: req.description, category: req.category, public: req.public, software: req.software, mc_version: req.mc_version.clone(), loader_version: req.loader_version.clone(), port,
            resources: req.resources, automation: Default::default(), map: Default::default(), public_address: req.public_address, java_major, launch, launch_jvm_args: vec![], archived: false,
            eula_accepted_at: Some(chrono::Utc::now().to_rfc3339()), created_at: chrono::Utc::now().to_rfc3339(), desired_running: false, first_run_commands: first,
        };
        let s = Arc::new(Server::new(self.data.join("servers").join(&id), cfg.clone(), if custom { ServerState::Stopped } else { ServerState::Installing }));
        props::for_version(&cfg.mc_version, &mut properties);
        properties.entry("motd".into()).or_insert_with(|| cfg.name.clone());
        properties.entry("online-mode".into()).or_insert_with(|| "true".into());
        props::write(&s.dir(), &properties)?;
        std::fs::write(s.dir().join("eula.txt"), "# Accepted by the server owner in ZMF Server Hosting\neula=true\n")?;
        self.db.put("server", &id, &cfg)?;
        self.servers.write().unwrap().insert(id.clone(), s.clone());
        self.push(Role::Readonly, json!({"type": "server_changed", "server_id": id}));
        if !custom {
            let (a, s2, start) = (self.clone(), s.clone(), req.start_after_install);
            tokio::spawn(async move { a.install_task(s2, pack, start).await });
        }
        Ok(s)
    }

    async fn install_task(self: Arc<Self>, s: Arc<Server>, pack: Option<PathBuf>, start: bool) {
        let r = async {
            let _g = self.begin(&s)?;
            self.install_software(&s, pack.as_deref()).await
        }
        .await;
        if let Some(p) = pack {
            std::fs::remove_file(p).ok();
        }
        match r {
            Ok(()) => {
                s.set_state(&self, ServerState::Stopped);
                if start {
                    if let Err(e) = self.start(&s).await {
                        s.rt.lock().unwrap().error = Some(format!("{e:#}"));
                        s.log(&self, "ERROR", format!("[ZMF] {e:#}"));
                        self.push(Role::Readonly, json!({"type": "server_changed", "server_id": s.id}));
                    }
                }
            }
            Err(e) => {
                s.rt.lock().unwrap().error = Some(format!("Installation failed: {e:#}"));
                s.log(&self, "ERROR", format!("[ZMF] Installation failed: {e:#}"));
                s.set_state(&self, ServerState::InstallFailed);
            }
        }
    }

    async fn install_software(self: &Arc<Self>, s: &Arc<Server>, pack: Option<&Path>) -> Result<()> {
        let c = s.cfg();
        let p = s.progress(self);
        p(&format!("Installing {} for Minecraft {}", c.software.id(), c.mc_version), None);
        let r = async {
            let i = adapters::install(&self.ctx, c.software, &c.mc_version, c.loader_version.as_deref(), &s.dir(), &p).await?;
            self.ctx.java.ensure(i.java_major, &p).await?;
            if let Some(pack) = pack {
                zmf_content::modpack::install(&self.ctx.versions, pack, &s.dir(), &p).await?;
            }
            self.edit(s, |c| {
                c.launch = Some(i.launch);
                c.java_major = i.java_major;
                c.loader_version = i.loader_version;
                c.launch_jvm_args = i.jvm_args;
            })?;
            Ok(())
        }
        .await;
        s.rt.lock().unwrap().progress = None;
        r
    }

    pub fn retry_install(self: &Arc<Self>, s: &Arc<Server>) -> Result<()> {
        ensure!(s.state() == ServerState::InstallFailed, "this server is already installed");
        s.set_state(self, ServerState::Installing);
        tokio::spawn(self.clone().install_task(s.clone(), None, false));
        Ok(())
    }

    // ---- running ----

    pub async fn start(self: &Arc<Self>, s: &Arc<Server>) -> Result<()> {
        // Serialises the limit, port and memory checks with the launch they protect.
        let _one = self.start_lock.lock().await;
        ensure!(!self.shutting_down.load(Ordering::Relaxed), "the engine is shutting down");
        let _g = self.begin(s)?;
        let c = s.cfg();
        ensure!(!s.state().active(), "the server is already running");
        ensure!(!c.archived, "restore this server from the archive first");
        ensure!(c.eula_accepted_at.is_some(), "accept the Minecraft EULA first");
        let launch = c.launch.as_ref().context("the server software is not installed")?;
        let (LaunchTarget::Jar(f) | LaunchTarget::ArgsFile(f)) = launch;
        ensure!(zmf_security::safe_join(&s.dir(), f)?.is_file(), "{f} is missing from the server folder");
        let active: Vec<_> = self.list().into_iter().filter(|o| o.state().active()).collect();
        ensure!(active.len() < MAX_ACTIVE_SERVERS, "two servers are already running. Stop one first (V0.1.0 supports {MAX_ACTIVE_SERVERS} at a time)");
        if let Some(o) = active.iter().find(|o| o.cfg.read().unwrap().port == c.port) {
            bail!("port {} is in use by {}", c.port, o.name());
        }
        ensure!(zmf_networking::port_free(c.port), "port {} is in use by another program", c.port);
        self.host.sample(&[], &self.data);
        let h = self.host.stats();
        ensure!(h.disk_free_mb == 0 || h.disk_free_mb > MIN_DISK_MB, "less than 2 GB of disk space is free");
        let need = c.resources.max_heap_mb as u64 + RESERVE_MB;
        ensure!(h.ram_available_mb > need, "not enough memory: {} MB is free, but this server may use {} MB and {RESERVE_MB} MB is kept for the computer. Lower its memory limit", h.ram_available_mb, c.resources.max_heap_mb);
        let java = self.ctx.java.ensure(c.java_major, &s.progress(self)).await?;
        s.spawn(self, java).await?;
        self.edit(s, |c| c.desired_running = true)?;
        Ok(())
    }

    pub async fn stop(self: &Arc<Self>, s: &Arc<Server>) -> Result<()> {
        self.edit(s, |c| c.desired_running = false)?;
        s.stop(self, STOP_WAIT).await
    }

    pub async fn restart(self: &Arc<Self>, s: &Arc<Server>) -> Result<()> {
        s.stop(self, STOP_WAIT).await?;
        self.start(s).await
    }

    /// Recover after an engine or computer restart.
    pub async fn resume(self: &Arc<Self>) {
        for s in self.list() {
            if let Some(pid) = self.db.get::<Value>("pid", &s.id).and_then(|v| v["pid"].as_u64()) {
                let dir = s.dir();
                if tokio::task::spawn_blocking(move || host::end_orphan(pid as u32, &dir)).await.unwrap_or(false) {
                    s.log(self, "WARN", "[ZMF] Ended a server process left over from a previous engine session".into());
                }
                self.db.del("pid", &s.id).ok();
            }
            self.db.left(&s.id, None);
        }
        let resume = self.settings.read().unwrap().resume_servers;
        for s in self.list() {
            let c = s.cfg();
            if c.automation.auto_start || (resume && c.desired_running) {
                if let Err(e) = self.start(&s).await {
                    s.log(self, "ERROR", format!("[ZMF] Automatic start failed: {e:#}"));
                    self.event("server_offline", Some(&s.id), &format!("{} did not start", c.name), &format!("{e:#}"));
                }
            }
        }
    }

    /// Stop every server cleanly; they are remembered as "should be running".
    pub async fn shutdown(self: &Arc<Self>) {
        self.shutting_down.store(true, Ordering::Relaxed);
        let all = self.list();
        futures_util::future::join_all(all.iter().map(|s| s.stop(self, STOP_WAIT))).await;
        for s in all.iter().filter(|s| s.state().active()) {
            s.kill().await.ok();
        }
    }

    // ---- backups ----

    /// Consistent backup of a running or stopped server. The caller holds the operation lock.
    async fn backup_locked(self: &Arc<Self>, s: &Arc<Server>, reason: &str, note: &str) -> Result<zmf_backup::Backup> {
        let running = s.state() == ServerState::Running;
        ensure!(running || !s.state().active(), "wait until the server has finished starting or stopping");
        let r = async {
            if running {
                // Flush everything, then keep the world files still while they are copied.
                s.send_and_wait(&["save-off", "save-all flush"], &["Saved the game", "Saved the world"], Duration::from_secs(120)).await.context("saving the world")?;
            }
            let (dir, dest, id, mc, reason, note, a, s2) = (s.dir(), s.backups(), s.id.clone(), s.cfg().mc_version, reason.to_string(), note.to_string(), self.clone(), s.clone());
            tokio::task::spawn_blocking(move || {
                zmf_backup::create(&dir, &dest, &id, &mc, &reason, &note, &|f| a.push(Role::Readonly, json!({"type": "progress", "server_id": s2.id, "message": "Backing up", "fraction": f})))
            })
            .await?
        }
        .await;
        if running {
            s.send("save-on").await.ok();
        }
        r
    }

    pub async fn backup(self: &Arc<Self>, s: &Arc<Server>, reason: &str, note: &str) -> Result<zmf_backup::Backup> {
        let _g = self.begin(s)?;
        let r = self.backup_locked(s, reason, note).await;
        match &r {
            Ok(b) => {
                let auto = s.cfg().automation;
                zmf_backup::prune(&s.backups(), auto.backup_keep as usize);
                let mut body = format!("{} MB, verified", b.bytes >> 20);
                if !auto.backup_copy_to.is_empty() {
                    let (src, dst) = (zmf_backup::path_of(&s.backups(), &b.id)?, PathBuf::from(&auto.backup_copy_to).join(&s.id));
                    let copied = async {
                        tokio::fs::create_dir_all(&dst).await?;
                        tokio::fs::copy(&src, dst.join(format!("{}.zip", b.id))).await
                    }
                    .await;
                    if let Err(e) = copied {
                        body += &format!(". Copy to {} failed: {e}", auto.backup_copy_to);
                    }
                }
                self.event("backup_complete", Some(&s.id), &format!("Backup of {} finished", s.name()), &body);
            }
            Err(e) => self.event("backup_failed", Some(&s.id), &format!("Backup of {} failed", s.name()), &format!("{e:#}")),
        }
        r
    }

    fn aside(&self, s: &Server) -> PathBuf {
        s.root.join("replaced").join(chrono::Local::now().format("%Y%m%d-%H%M%S%3f").to_string())
    }

    pub async fn restore(self: &Arc<Self>, s: &Arc<Server>, id: &str) -> Result<String> {
        let _g = self.begin(s)?;
        self.need_stopped(s)?;
        let backup = zmf_backup::list(&s.backups()).into_iter().find(|b| b.id == id).context("backup not found")?;
        let aside = self.aside(s);
        let (b, d, a, id) = (s.backups(), s.dir(), aside.clone(), id.to_string());
        tokio::task::spawn_blocking(move || zmf_backup::restore(&b, &id, &d, &a)).await??;
        // A backup from before an upgrade must run on the version that wrote it.
        if backup.mc_version != s.cfg().mc_version {
            self.edit(s, |c| {
                c.mc_version = backup.mc_version.clone();
                c.loader_version = None;
            })?;
            self.install_software(s, None).await?;
        }
        self.world_replaced(s).await;
        Ok(aside.display().to_string())
    }

    async fn world_replaced(&self, s: &Arc<Server>) {
        let s = s.clone();
        tokio::task::spawn_blocking(move || {
            s.world.set_level(&s.level_name());
            s.world.reset();
            s.scan_now.store(true, Ordering::Relaxed);
        })
        .await
        .ok();
    }

    /// Replace the world with one from a ZIP. The previous world is moved aside, not deleted.
    pub async fn import_world(self: &Arc<Self>, s: &Arc<Server>, zip: PathBuf) -> Result<()> {
        let _g = self.begin(s)?;
        self.need_stopped(s)?;
        let (dir, level, aside, mc) = (s.dir(), s.level_name(), self.aside(s), s.cfg().mc_version);
        tokio::task::spawn_blocking(move || -> Result<()> {
            let root = world_root(&zip)?;
            let staging = dir.with_extension("importing");
            std::fs::remove_dir_all(&staging).ok();
            let r = (|| {
                zmf_security::extract_zip(&zip, &staging.join(&level), &root, &Default::default())?;
                let meta = zmf_worldvision::World::new(staging.clone(), &level, staging.join(".none")).meta();
                if let Some(v) = meta.version.filter(|v| v.starts_with(|c: char| c.is_ascii_digit()) && cmp_versions(v, &mc).is_gt()) {
                    bail!("this world was saved by Minecraft {v}, which is newer than the server ({mc}). Worlds cannot be downgraded");
                }
                zmf_backup::swap_in(&staging, &dir, &aside, &[level.clone().into()])
            })();
            std::fs::remove_dir_all(&staging).ok();
            r
        })
        .await??;
        self.world_replaced(s).await;
        Ok(())
    }

    // ---- maintenance ----

    pub async fn update(self: &Arc<Self>, s: &Arc<Server>, mc: String, loader: Option<String>) -> Result<()> {
        let g = self.begin(s)?;
        self.need_stopped(s)?;
        let c = s.cfg();
        ensure!(c.software != Software::Custom, "replace the JAR in the file manager instead");
        let offered = adapters::game_versions(&self.ctx, c.software, true).await?;
        // Snapshot names do not sort, so compare by position in the official (newest first) list.
        let pos = |v: &str| offered.iter().position(|o| o.id == v);
        let new = pos(&mc).with_context(|| format!("{} is not available for Minecraft {mc}", c.software.id()))?;
        let older = pos(&c.mc_version).map_or(cmp_versions(&mc, &c.mc_version).is_lt(), |old| new > old);
        ensure!(!older, "a world cannot be downgraded from {} to {mc}. Restore a backup made on {mc} instead", c.mc_version);
        self.backup_locked(s, "pre-update", &format!("Before updating {} to {mc}", c.mc_version)).await.context("the safety backup failed, so nothing was changed")?;
        s.set_state(self, ServerState::Installing);
        let (a, s) = (self.clone(), s.clone());
        tokio::spawn(async move {
            let _g = g;
            let r = async {
                a.edit(&s, |c| {
                    c.mc_version = mc;
                    c.loader_version = loader;
                })?;
                a.install_software(&s, None).await
            }
            .await;
            if let Err(e) = r {
                // The old software is still in place: go back to it.
                a.edit(&s, |n| *n = ServerConfig { desired_running: n.desired_running, ..c }).ok();
                s.rt.lock().unwrap().error = Some(format!("Update failed: {e:#}"));
                s.log(&a, "ERROR", format!("[ZMF] Update failed, the previous version was kept: {e:#}"));
            }
            s.set_state(&a, ServerState::Stopped);
        });
        Ok(())
    }

    pub async fn duplicate(self: &Arc<Self>, s: &Arc<Server>, name: &str) -> Result<Arc<Server>> {
        let _g = self.begin(s)?;
        self.need_stopped(s)?;
        ensure!((1..=60).contains(&name.trim().chars().count()), "enter a name for the copy");
        let size = host::dir_size_mb(&s.dir());
        ensure!(host::disk(&self.data).1 > size + MIN_DISK_MB, "not enough disk space for a copy ({size} MB)");
        let id = uuid::Uuid::new_v4().to_string();
        let mut c = s.cfg();
        (c.id, c.name, c.port, c.desired_running, c.created_at) = (id.clone(), name.trim().into(), self.free_port()?, false, chrono::Utc::now().to_rfc3339());
        c.automation.auto_start = false;
        c.public_address.clear();
        let root = self.data.join("servers").join(&id);
        let (from, to) = (s.dir(), root.join("server"));
        tokio::task::spawn_blocking(move || copy_dir(&from, &to)).await??;
        self.db.put("server", &id, &c)?;
        if let Some(i) = self.db.get::<Vec<Installed>>("content", &s.id) {
            self.db.put("content", &id, &i)?;
        }
        let n = Arc::new(Server::new(root, c, ServerState::Stopped));
        self.servers.write().unwrap().insert(id, n.clone());
        Ok(n)
    }

    /// Move the server's folder to the trash, from which it is purged after seven days.
    pub async fn delete(self: &Arc<Self>, s: &Arc<Server>, confirm: &str) -> Result<()> {
        let _g = self.begin(s)?;
        self.need_stopped(s)?;
        ensure!(confirm == s.name(), "type the server's exact name to delete it");
        // The path is built from a UUID the engine generated, never from user input.
        let root = self.data.join("servers").join(&s.id);
        ensure!(root == s.root && uuid::Uuid::parse_str(&s.id).is_ok(), "unexpected server folder");
        if root.exists() {
            std::fs::rename(&root, self.data.join("trash").join(format!("{}-{}", now(), s.id))).context("a file in the server folder is still open")?;
        }
        self.servers.write().unwrap().remove(&s.id);
        self.db.forget_server(&s.id)?;
        self.push(Role::Readonly, json!({"type": "server_changed", "server_id": s.id}));
        Ok(())
    }

    // ---- content ----

    pub fn content(&self) -> Content {
        let k = self.settings.read().unwrap().curseforge_key.clone();
        Content { net: self.ctx.versions.clone(), curseforge_key: (!k.is_empty()).then_some(k) }
    }
    pub fn content_dir(&self, s: &Server) -> Result<PathBuf> {
        let c = s.cfg();
        let sub = c.software.content_dir().with_context(|| format!("{} servers do not load mods or plugins", c.software.id()))?;
        let d = s.dir().join(sub);
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    pub async fn install_content(self: &Arc<Self>, s: &Arc<Server>, provider: &str, project: &str, release: Option<&str>) -> Result<Vec<Installed>> {
        let _g = self.begin(s)?;
        self.need_stopped(s)?;
        let (dir, c) = (self.content_dir(s)?, s.cfg());
        if s.world.world_dir().exists() {
            self.backup_locked(s, "pre-content", &format!("Before installing {project}")).await.context("the safety backup failed, so nothing was changed")?;
        }
        let mut have: Vec<Installed> = self.db.get("content", &s.id).unwrap_or_default();
        let r = self.content().install(provider, project, release, &c.mc_version, zmf_content::accepted_loaders(c.software.id()), &dir, &have, &s.progress(self)).await;
        s.rt.lock().unwrap().progress = None;
        let new = r?;
        for n in &new {
            // An update replaces the file of the previous release.
            for old in have.iter().filter(|h| h.provider == n.provider && h.project == n.project && h.file_name != n.file_name) {
                for f in [old.file_name.clone(), format!("{}.disabled", old.file_name)] {
                    std::fs::remove_file(zmf_security::safe_join(&dir, &f)?).ok();
                }
            }
            have.retain(|h| !(h.provider == n.provider && h.project == n.project));
            have.push(n.clone());
        }
        self.db.put("content", &s.id, &have)?;
        Ok(new)
    }

    // ---- background work ----

    pub fn spawn_background(self: &Arc<Self>) {
        tokio::spawn(self.clone().metrics_loop());
        tokio::spawn(self.clone().schedule_loop());
        let a = self.clone();
        std::thread::Builder::new().name("worldvision".into()).spawn(move || crate::maps::run(a)).expect("map thread");
    }

    fn alert(&self, kind: &str, key: String, server: Option<&str>, title: &str, body: &str) {
        let mut a = self.alerts.lock().unwrap();
        if a.get(&key).is_some_and(|t| t.elapsed() < Duration::from_secs(1800)) {
            return;
        }
        a.insert(key, Instant::now());
        drop(a);
        self.event(kind, server, title, body);
    }

    async fn metrics_loop(self: Arc<Self>) {
        let (mut hot, mut tick) = (0, 0u32);
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let list = self.list();
            let pids: Vec<_> = list.iter().map(|s| s.rt.lock().unwrap().pid).collect();
            let stats = self.host.sample(&pids, &self.data);
            if tick % 60 == 0 {
                for s in list.clone() {
                    tokio::task::spawn_blocking(move || {
                        let mb = host::dir_size_mb(&s.dir());
                        s.rt.lock().unwrap().disk_mb = Some(mb);
                    });
                }
            }
            tick = tick.wrapping_add(1);
            for (s, p) in list.iter().zip(stats) {
                let c = s.cfg();
                let mut rt = s.rt.lock().unwrap();
                if c.resources.storage_budget_mb > 0 && rt.disk_mb.is_some_and(|d| d > c.resources.storage_budget_mb) {
                    self.alert("low_storage", format!("budget-{}", s.id), Some(&s.id), &format!("{} is over its storage budget", c.name), "");
                }
                let Some(p) = p else { continue };
                let m = Metrics {
                    time: now(), cpu_percent: Some(p.cpu), rss_mb: Some(p.rss_mb), heap_max_mb: Some(c.resources.max_heap_mb as u64), uptime_secs: rt.started.map(|t| t.elapsed().as_secs()),
                    players: (rt.state == ServerState::Running).then_some(rt.players.len() as u32), tps: rt.tps, mspt: rt.mspt, disk_mb: rt.disk_mb,
                };
                if rt.metrics.len() >= 720 {
                    rt.metrics.pop_front();
                }
                rt.metrics.push_back(m.clone());
                drop(rt);
                self.push(Role::Readonly, json!({"type": "metrics", "server_id": s.id, "metrics": m}));
            }
            let h = self.host.stats();
            self.push(Role::Readonly, json!({"type": "host", "host": h}));
            if h.ram_total_mb > 0 && h.ram_available_mb * 100 / h.ram_total_mb < 6 {
                self.alert("high_ram", "ram".into(), None, "Memory is almost full", &format!("{} MB of {} MB is free", h.ram_available_mb, h.ram_total_mb));
            }
            hot = if h.cpu_percent > 95.0 { hot + 1 } else { 0 };
            if hot == 12 {
                self.alert("high_cpu", "cpu".into(), None, "Processor at full load", "The hosting computer has been above 95% for a minute.");
            }
            if h.disk_total_mb > 0 && h.disk_free_mb < 5120 {
                self.alert("low_storage", "disk".into(), None, "Storage is running low", &format!("{} MB is free", h.disk_free_mb));
            }
        }
    }

    async fn schedule_loop(self: Arc<Self>) {
        let mut last_minute = String::new();
        let mut last_versions = Instant::now() - Duration::from_secs(86400);
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let minute = chrono::Local::now().format("%H:%M").to_string();
            let new_minute = minute != last_minute;
            last_minute = minute.clone();
            for s in self.list() {
                let c = s.cfg();
                if new_minute && c.automation.daily_restart == minute && s.state() == ServerState::Running {
                    let (a, s) = (self.clone(), s.clone());
                    tokio::spawn(async move {
                        a.event("scheduled_restart", Some(&s.id), &format!("{} restarts in 60 seconds", s.name()), "");
                        s.send("say Scheduled restart in 60 seconds").await.ok();
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        if s.state() == ServerState::Running {
                            if let Err(e) = a.restart(&s).await {
                                a.event("server_offline", Some(&s.id), &format!("Restart of {} failed", s.name()), &format!("{e:#}"));
                            }
                        }
                    });
                }
                let every = c.automation.backup_interval_hours as i64 * 3600;
                // Only while running: a stopped world does not change.
                if every > 0 && s.state() == ServerState::Running {
                    let last = zmf_backup::list(&s.backups()).first().and_then(|b| chrono::DateTime::parse_from_rfc3339(&b.created_at).ok()).or_else(|| chrono::DateTime::parse_from_rfc3339(&c.created_at).ok());
                    if last.is_none_or(|l| now() - l.timestamp() >= every) {
                        let (a, s) = (self.clone(), s.clone());
                        tokio::spawn(async move { a.backup(&s, "scheduled", "").await.ok() });
                    }
                }
            }
            if last_versions.elapsed() > Duration::from_secs(6 * 3600) {
                last_versions = Instant::now();
                self.purge_trash();
                self.check_new_release().await;
            }
        }
    }

    async fn check_new_release(&self) {
        let Ok(v) = self.ctx.versions.list(false).await else { return };
        let Some(newest) = v.first().map(|v| v.id.clone()) else { return };
        let known: Option<String> = self.db.get("settings", "newest_release");
        if known.as_ref() != Some(&newest) {
            self.db.put("settings", "newest_release", &newest).ok();
            if known.is_some() {
                self.event("minecraft_update", None, &format!("Minecraft {newest} is available"), "Back up before updating a server.");
            }
        }
    }

    fn purge_trash(&self) {
        for e in std::fs::read_dir(self.data.join("trash")).into_iter().flatten().flatten() {
            let t: Option<i64> = e.file_name().to_string_lossy().split('-').next().and_then(|t| t.parse().ok());
            if t.is_some_and(|t| now() - t > 7 * 86400) {
                std::fs::remove_dir_all(e.path()).ok();
            }
        }
    }

    /// What clients show for one server.
    pub fn view(&self, s: &Server) -> Value {
        let c = s.cfg();
        let has_icon = s.dir().join("server-icon.png").exists();
        let rt = s.rt.lock().unwrap();
        json!({
            "config": c, "state": rt.state, "error": rt.error, "has_icon": has_icon,
            "progress": rt.progress.as_ref().map(|p| json!({"message": p.0, "fraction": p.1})),
            "metrics": rt.metrics.back().filter(|_| rt.pid.is_some()), "disk_mb": rt.disk_mb,
            "uptime_secs": rt.started.map(|t| t.elapsed().as_secs()),
            "players": rt.players.iter().map(|(n, o)| json!({"name": n, "uuid": o.uuid, "since": o.since})).collect::<Vec<_>>(),
            "live_positions": at_least(&c.mc_version, "1.13"),
        })
    }
}

/// Folder inside a ZIP that holds the outermost level.dat.
fn world_root(zip: &Path) -> Result<String> {
    let z = zip::ZipArchive::new(std::fs::File::open(zip)?).context("not a valid ZIP archive")?;
    let n = z.file_names().flatten().filter(|n| n.rsplit(['/', '\\']).next() == Some("level.dat")).min_by_key(|n| n.matches(['/', '\\']).count()).context("no Minecraft world (level.dat) in this archive")?;
    Ok(n[..n.len() - "level.dat".len()].replace('\\', "/"))
}

pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = e.file_type()?;
        let dst = to.join(e.file_name());
        if t.is_dir() {
            copy_dir(&e.path(), &dst)?;
        } else if t.is_file() && e.file_name() != "session.lock" {
            std::fs::copy(e.path(), dst)?;
        }
    }
    Ok(())
}
