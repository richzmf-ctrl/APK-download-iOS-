//! Console setup wizard and pairing codes.
use crate::app::Settings;
use crate::db::Db;
use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;
use zmf_protocol::Role;

fn ask(q: &str, default: &str) -> Result<String> {
    print!("{q} [{default}]: ");
    std::io::stdout().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    let s = s.trim();
    Ok(if s.is_empty() { default.into() } else { s.into() })
}
fn yes(q: &str, default: bool) -> Result<bool> {
    Ok(ask(q, if default { "yes" } else { "no" })?.to_lowercase().starts_with('y'))
}

/// `zmfhosting://pair?…` carries the certificate fingerprint, so the phone can verify the engine.
fn link(host: &str, port: u16, code: &str, fp: &str) -> String {
    format!("zmfhosting://pair?host={host}&port={port}&code={code}&fp={fp}")
}

pub fn pair(data: &Path, role: Role, link_only: bool) -> Result<()> {
    std::fs::create_dir_all(data.join("tls")).with_context(|| format!("cannot write to {}. On Windows, run this as administrator", data.display()))?;
    let db = Db::open(&data.join("engine.db")).context("cannot open the engine database. On Windows, run this as administrator")?;
    let fp = crate::tls::ensure(&data.join("tls"))?;
    let port = db.get::<Settings>("settings", "engine").unwrap_or_default().api_port;
    let code = db.new_pairing(role, 600)?;
    let addrs = zmf_networking::local_addresses();
    let host = addrs.first().map_or("127.0.0.1".into(), |a| if a.is_ipv6() { format!("[{a}]") } else { a.to_string() });
    let l = link(&host, port, &code, &fp);
    if link_only {
        println!("{l}");
        return Ok(());
    }
    let qr = qrcode::QrCode::new(&l)?.render::<char>().quiet_zone(true).module_dimensions(2, 1).light_color('█').dark_color(' ').build();
    println!("\n{qr}\n\nScan this with the ZMF Server Hosting app, or enter it by hand:\n");
    println!("  Address      {host}:{port}");
    if addrs.len() > 1 {
        println!("  Also try     {}", addrs[1..].iter().map(|a| a.to_string()).collect::<Vec<_>>().join(", "));
    }
    println!("  Code         {}-{}   ({role:?}, works once, expires in 10 minutes)", &code[..5], &code[5..]);
    println!("  Fingerprint  {}…", fp.as_bytes()[..16].chunks(4).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join(" "));
    println!("\nThe engine must be running for the phone to connect.");
    Ok(())
}

pub fn wizard(data: &Path) -> Result<()> {
    println!("ZMF SERVER HOSTING — V0.1.0, The Beginning\nHosting engine setup\n");
    std::fs::create_dir_all(data).with_context(|| format!("cannot create {}. Run this as administrator", data.display()))?;
    let db = Db::open(&data.join("engine.db"))?;
    let mut s: Settings = db.get("settings", "engine").unwrap_or_default();
    let h = crate::host::Host::new();
    h.sample(&[], data);
    let i = h.stats();
    println!("This computer: {}, {} threads, {} MB memory, {} MB free disk space", i.cpu_name, i.cpus, i.ram_total_mb, i.disk_free_mb);
    println!("Data folder:   {}\n", data.display());
    if i.ram_total_mb < 8000 {
        println!("Note: with less than 8 GB of memory, run one server at a time or lower each server's limit.\n");
    }
    s.engine_name = ask("Name of this computer in the app", &s.engine_name)?;
    s.api_port = ask("Management port", &s.api_port.to_string())?.parse().context("the port must be a number from 1 to 65535")?;
    s.resume_servers = yes("Restart servers that were running after Windows restarts?", s.resume_servers)?;
    db.put("settings", "engine", &s)?;
    #[cfg(windows)]
    {
        if yes("Allow the phone app and Minecraft players through Windows Firewall on private networks?", true)? {
            crate::service::firewall(s.api_port)?;
        }
        if yes("Install the background service, so servers keep running when nobody is signed in?", true)? {
            crate::service::install(data)?;
        }
    }
    println!("\nThe management port is for your own devices. Do not forward it on your router; use a VPN such as Tailscale or WireGuard to manage servers away from home.");
    pair(data, Role::Owner, false)
}
