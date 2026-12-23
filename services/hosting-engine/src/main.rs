//! ZMF Hosting Engine — runs Minecraft Java servers and the management API.
mod api;
mod app;
mod community;
mod db;
mod host;
mod maps;
mod props;
mod server;
#[cfg(windows)]
mod service;
mod setup;
mod tls;

use anyhow::{Context, Result};
use app::App;
use clap::{Parser, Subcommand};
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use zmf_protocol::Role;

#[derive(Parser)]
#[command(name = "zmf-engine", version, about = "ZMF Hosting Engine — two worlds, endless adventures")]
struct Cli {
    /// Folder for servers, backups and settings.
    #[arg(long, global = true, env = "ZMF_DATA")]
    data: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the engine in this window (default).
    Run,
    /// First-run setup wizard.
    Setup,
    /// Create a one-time pairing code.
    Pair {
        #[arg(long, default_value = "owner")]
        role: Role,
        /// Print only the pairing link.
        #[arg(long)]
        link: bool,
    },
    /// Install, uninstall or control the Windows service.
    #[cfg(windows)]
    Service {
        #[command(subcommand)]
        action: service::Action,
    },
}

/// Portable: a `data` folder beside the program. Installed: the shared program-data folder.
fn data_dir(cli: &Option<PathBuf>) -> Result<PathBuf> {
    if let Some(d) = cli {
        return Ok(std::path::absolute(d)?);
    }
    let exe = std::env::current_exe()?;
    let beside = exe.parent().context("no program folder")?;
    if beside.join("portable.txt").exists() {
        return Ok(beside.join("data"));
    }
    if cfg!(windows) {
        return Ok(PathBuf::from(std::env::var("ProgramData").unwrap_or(r"C:\ProgramData".into())).join("ZMF Hosting Engine"));
    }
    Ok(PathBuf::from(std::env::var("HOME").context("HOME is not set")?).join(".zmf-hosting-engine"))
}

fn log_to(data: &Path, console: bool) -> tracing_appender::non_blocking::WorkerGuard {
    use tracing_subscriber::prelude::*;
    let file = tracing_appender::rolling::Builder::new().rotation(tracing_appender::rolling::Rotation::DAILY).filename_prefix("engine").filename_suffix("log").max_log_files(14).build(data.join("logs")).expect("log folder");
    let (w, g) = tracing_appender::non_blocking(file);
    let filter = tracing_subscriber::filter::Targets::new().with_default(tracing::Level::INFO).with_target("hickory", tracing::Level::ERROR);
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_ansi(false).with_writer(w))
        .with(console.then(tracing_subscriber::fmt::layer))
        .try_init()
        .ok();
    g
}

/// Serve until `stop` resolves, then shut every Minecraft server down cleanly.
pub async fn serve(data: PathBuf, stop: impl Future<Output = ()>) -> Result<()> {
    // ring needs no C toolchain on Windows; its lack of post-quantum exchange is acceptable on a LAN.
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider().install_default().ok();
    let app = App::open(&data)?;
    let s = app.settings.read().unwrap().clone();
    let addr = SocketAddr::new(s.bind.parse().context("invalid listen address")?, s.api_port);
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(data.join("tls/cert.pem"), data.join("tls/key.pem")).await?;
    let listener = std::net::TcpListener::bind(addr).with_context(|| format!("port {} is in use. Is the engine already running?", s.api_port))?;
    listener.set_nonblocking(true)?;
    tracing::info!("ZMF Hosting Engine {} on https://{addr}, data in {}", env!("CARGO_PKG_VERSION"), data.display());
    let handle = axum_server::Handle::new();
    let svc = api::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let https = tokio::spawn(axum_server::from_tcp_rustls(listener, tls)?.handle(handle.clone()).serve(svc));
    if s.community_enabled {
        let l = tokio::net::TcpListener::bind((s.bind.as_str(), s.community_port)).await.context("the community port is in use")?;
        let svc = community::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(l, svc).await });
    }
    app.spawn_background();
    let a = app.clone();
    tokio::spawn(async move { a.resume().await });
    tokio::select! {
        _ = stop => tracing::info!("stopping"),
        r = https => r??,
    }
    app.shutdown().await;
    handle.graceful_shutdown(Some(std::time::Duration::from_secs(2)));
    tracing::info!("stopped");
    Ok(())
}

async fn interrupted() {
    #[cfg(unix)]
    {
        let mut t = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal handler");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = t.recv() => {} }
    }
    #[cfg(windows)]
    {
        let (mut close, mut down) = (tokio::signal::windows::ctrl_close().unwrap(), tokio::signal::windows::ctrl_shutdown().unwrap());
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = close.recv() => {}, _ = down.recv() => {} }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let data = data_dir(&cli.data)?;
    // `service run` is started by Windows and must not touch the console.
    #[cfg(windows)]
    if let Some(Cmd::Service { action }) = cli.cmd {
        return service::run(action, data);
    }
    std::fs::create_dir_all(&data).with_context(|| format!("cannot create {}", data.display()))?;
    match cli.cmd.unwrap_or(Cmd::Run) {
        Cmd::Run => {
            let _g = log_to(&data, true);
            tokio::runtime::Runtime::new()?.block_on(serve(data, interrupted()))
        }
        Cmd::Setup => setup::wizard(&data),
        Cmd::Pair { role, link } => setup::pair(&data, role, link),
        #[cfg(windows)]
        Cmd::Service { .. } => unreachable!(),
    }
}
