//! Windows service registration and entry point.
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;
use windows_service::service::*;
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

const NAME: &str = "ZMFHostingEngine";
/// A virtual account: no password, no administrator rights, access only to the data folder.
const ACCOUNT: &str = r"NT SERVICE\ZMFHostingEngine";

#[derive(Subcommand)]
pub enum Action {
    /// Register and start the service (administrator).
    Install,
    /// Stop and remove the service. Servers and backups are kept.
    Uninstall,
    Start,
    Stop,
    /// Used by Windows.
    #[command(hide = true)]
    Run,
}

static DATA: OnceLock<PathBuf> = OnceLock::new();
windows_service::define_windows_service!(ffi_main, service_main);

pub fn run(a: Action, data: PathBuf) -> Result<()> {
    match a {
        Action::Run => {
            DATA.set(data).ok();
            windows_service::service_dispatcher::start(NAME, ffi_main)?;
            Ok(())
        }
        Action::Install => install(&data),
        Action::Uninstall => uninstall(),
        Action::Start => Ok(open(ServiceAccess::START)?.start::<&str>(&[])?),
        Action::Stop => stop(),
    }
}

fn open(a: ServiceAccess) -> Result<Service> {
    let m = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    m.open_service(NAME, a).context("the service is not installed, or this needs administrator rights")
}

fn tool(exe: &str, args: &[&str]) -> Result<()> {
    let o = Command::new(exe).args(args).output().with_context(|| format!("running {exe}"))?;
    if !o.status.success() {
        bail!("{exe} failed: {}{}", String::from_utf8_lossy(&o.stdout).trim(), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(())
}

pub fn install(data: &Path) -> Result<()> {
    std::fs::create_dir_all(data)?;
    let m = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).context("installing the service needs administrator rights")?;
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: "ZMF Hosting Engine".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe()?,
        launch_arguments: vec!["--data".into(), data.as_os_str().into(), "service".into(), "run".into()],
        dependencies: vec![],
        account_name: Some(ACCOUNT.into()),
        account_password: None,
    };
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP | ServiceAccess::CHANGE_CONFIG;
    let s = match m.open_service(NAME, access) {
        Ok(s) => {
            stop().ok();
            s.change_config(&info)?;
            s
        }
        Err(_) => m.create_service(&info, access)?,
    };
    s.set_description("Runs Minecraft servers and the ZMF Server Hosting management API.")?;
    s.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(10) }; 3]),
    })?;
    // Only the service, SYSTEM and administrators may read keys, tokens and worlds.
    // Well-known SIDs, because group names are translated on non-English Windows.
    let d = data.to_string_lossy().to_string();
    tool("icacls", &[&d, "/inheritance:r", "/grant:r", &format!("{ACCOUNT}:(OI)(CI)M"), "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F", "/T", "/C", "/Q"])?;
    s.start::<&str>(&[]).context("starting the service")?;
    println!("The background service is installed and running.");
    Ok(())
}

fn stop() -> Result<()> {
    let s = open(ServiceAccess::STOP | ServiceAccess::QUERY_STATUS)?;
    if s.query_status()?.current_state != ServiceState::Stopped {
        s.stop()?;
        for _ in 0..150 {
            if s.query_status()?.current_state == ServiceState::Stopped {
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        bail!("the service did not stop in time");
    }
    Ok(())
}

fn uninstall() -> Result<()> {
    stop().ok();
    open(ServiceAccess::DELETE)?.delete()?;
    Command::new("netsh").args(["advfirewall", "firewall", "delete", "rule", "name=ZMF Hosting Engine"]).output().ok();
    println!("The service was removed. Servers and backups were kept.");
    Ok(())
}

/// Private and domain networks only.
pub fn firewall(port: u16) -> Result<()> {
    Command::new("netsh").args(["advfirewall", "firewall", "delete", "rule", "name=ZMF Hosting Engine"]).output().ok();
    for p in [port.to_string(), "25565-25664".into()] {
        tool("netsh", &["advfirewall", "firewall", "add", "rule", "name=ZMF Hosting Engine", "dir=in", "action=allow", "protocol=TCP", &format!("localport={p}"), "profile=private,domain"])?;
    }
    Ok(())
}

fn service_main(_: Vec<OsString>) {
    let data = DATA.get().cloned().unwrap_or_default();
    let _g = crate::log_to(&data, false);
    if let Err(e) = serve_service(data) {
        tracing::error!("{e:#}");
    }
}

fn serve_service(data: PathBuf) -> Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let h = service_control_handler::register(NAME, move |c| match c {
        ServiceControl::Stop | ServiceControl::Preshutdown => {
            tx.send(()).ok();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let state = |s, code, hint| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: s,
        // Preshutdown gives servers time to save while Windows restarts.
        controls_accepted: if s == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN } else { ServiceControlAccept::empty() },
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: Duration::from_secs(hint),
        process_id: None,
    };
    h.set_service_status(state(ServiceState::Running, 0, 0))?;
    let r = tokio::runtime::Runtime::new()?.block_on(crate::serve(data, async {
        rx.recv().await;
        h.set_service_status(state(ServiceState::StopPending, 0, 130)).ok();
    }));
    // A non-zero code makes Windows apply the restart policy.
    h.set_service_status(state(ServiceState::Stopped, r.is_err() as u32, 0))?;
    r
}
