//! Measurements of the computer the engine runs on.
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;
use sysinfo::{Disks, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System};

#[derive(Clone, Default, Serialize)]
pub struct HostStats {
    pub cpu_percent: f32,
    pub cpu_name: String,
    pub cpus: usize,
    pub ram_total_mb: u64,
    pub ram_used_mb: u64,
    pub ram_available_mb: u64,
    pub disk_total_mb: u64,
    pub disk_free_mb: u64,
    /// Bytes per second since the previous sample.
    pub net_rx: u64,
    pub net_tx: u64,
    /// The engine itself, including map rendering.
    pub engine_cpu_percent: f32,
    pub engine_rss_mb: u64,
}

pub struct Host {
    inner: Mutex<(System, Networks, std::time::Instant)>,
    pub last: Mutex<HostStats>,
}

#[derive(Default, Clone, Copy)]
pub struct ProcStats {
    pub cpu: f32,
    pub rss_mb: u64,
}

impl Host {
    pub fn new() -> Self {
        let mut s = System::new();
        s.refresh_cpu_all();
        s.refresh_memory();
        let h = Self { inner: Mutex::new((s, Networks::new_with_refreshed_list(), std::time::Instant::now())), last: Default::default() };
        h.sample(&[], Path::new("."));
        h
    }

    pub fn sample(&self, pids: &[Option<u32>], data: &Path) -> Vec<Option<ProcStats>> {
        let mut g = self.inner.lock().unwrap();
        let (sys, net, at) = &mut *g;
        sys.refresh_cpu_all();
        sys.refresh_memory();
        net.refresh(true);
        let secs = at.elapsed().as_secs_f64().max(0.1);
        *at = std::time::Instant::now();
        let me = std::process::id();
        let mut want: Vec<Pid> = pids.iter().flatten().map(|p| Pid::from_u32(*p)).collect();
        want.push(Pid::from_u32(me));
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&want), true, ProcessRefreshKind::nothing().with_cpu().with_memory());
        let cpus = sys.cpus().len().max(1);
        // sysinfo reports per-core percent; normalise to the whole computer.
        let get = |p: u32| sys.process(Pid::from_u32(p)).map(|p| ProcStats { cpu: p.cpu_usage() / cpus as f32, rss_mb: p.memory() >> 20 });
        let own = get(me).unwrap_or_default();
        let (total, free) = disk(data);
        *self.last.lock().unwrap() = HostStats {
            cpu_percent: sys.global_cpu_usage(),
            cpu_name: sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            cpus,
            ram_total_mb: sys.total_memory() >> 20,
            ram_used_mb: sys.used_memory() >> 20,
            ram_available_mb: sys.available_memory() >> 20,
            disk_total_mb: total,
            disk_free_mb: free,
            net_rx: (net.values().map(|n| n.received()).sum::<u64>() as f64 / secs) as u64,
            net_tx: (net.values().map(|n| n.transmitted()).sum::<u64>() as f64 / secs) as u64,
            engine_cpu_percent: own.cpu,
            engine_rss_mb: own.rss_mb,
        };
        pids.iter().map(|p| p.and_then(get)).collect()
    }

    pub fn stats(&self) -> HostStats {
        self.last.lock().unwrap().clone()
    }
}

/// (total, free) MB of the volume holding `path`.
pub fn disk(path: &Path) -> (u64, u64) {
    let p = path.canonicalize().unwrap_or(path.to_path_buf());
    // Windows canonical paths carry a \\?\ prefix that mount points lack.
    let p = std::path::PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"));
    let disks = Disks::new_with_refreshed_list();
    disks.iter().filter(|d| p.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len()).map_or((0, 0), |d| (d.total_space() >> 20, d.available_space() >> 20))
}

pub fn dir_size_mb(p: &Path) -> u64 {
    fn walk(p: &Path) -> u64 {
        std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => walk(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        }).sum()
    }
    walk(p) >> 20
}

fn with_process<T>(pid: u32, f: impl FnOnce(&sysinfo::Process) -> T) -> Option<T> {
    let mut s = System::new();
    let p = Pid::from_u32(pid);
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, ProcessRefreshKind::everything());
    s.process(p).map(f)
}

pub fn kill_pid(pid: u32) {
    with_process(pid, |p| p.kill());
}

/// End a Java process left over from an engine that did not shut down cleanly, but only if
/// the pid still belongs to a Java process working in `dir`.
pub fn end_orphan(pid: u32, dir: &Path) -> bool {
    let ours = |p: &sysinfo::Process| {
        let java = p.name().to_string_lossy().to_lowercase().starts_with("java");
        let same = |c: &Path| c.canonicalize().ok() == dir.canonicalize().ok();
        // Windows may not reveal another process's working directory; the name must do there.
        java && p.cwd().map_or(cfg!(windows), same)
    };
    let found = with_process(pid, |p| {
        let o = ours(p);
        // SIGTERM makes Minecraft save. Windows has no equivalent for a windowless process.
        if o && p.kill_with(Signal::Term) != Some(true) {
            p.kill();
        }
        o
    });
    if found != Some(true) {
        return false;
    }
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if with_process(pid, |_| ()).is_none() {
            return true;
        }
    }
    kill_pid(pid);
    true
}
