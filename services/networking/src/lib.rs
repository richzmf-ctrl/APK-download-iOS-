//! ZMF NetworkDNA V1 — addresses, server-list ping, RCON and reachability.
pub mod rcon;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// IPv4/IPv6 addresses of this computer, without loopback and link-local.
pub fn local_addresses() -> Vec<IpAddr> {
    let mut v: Vec<IpAddr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && !i.is_link_local())
        .map(|i| i.ip())
        .collect();
    v.sort_by_key(|i| (i.is_ipv6(), !is_private(*i)));
    v
}

/// Loopback, LAN, carrier-grade NAT (used by Tailscale) and IPv6 unique-local.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local() || (v.octets()[0] == 100 && (64..128).contains(&v.octets()[1])),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || v.to_ipv4_mapped().is_some_and(|m| is_private(IpAddr::V4(m))),
    }
}

pub fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("0.0.0.0", port)).is_ok()
}

/// Resolve like the Minecraft client: `_minecraft._tcp` SRV when no port is given, else 25565.
pub async fn resolve(address: &str) -> Result<(SocketAddr, String)> {
    let address = address.trim();
    if let Ok(a) = address.parse::<SocketAddr>() {
        return Ok((a, a.ip().to_string()));
    }
    let (host, port) = match address.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h.to_string(), Some(p.parse::<u16>().context("invalid port")?)),
        _ => (address.trim_matches(['[', ']']).to_string(), None),
    };
    if host.is_empty() {
        bail!("empty address");
    }
    let (mut target, mut p) = (host.clone(), port.unwrap_or(25565));
    if port.is_none() && host.parse::<IpAddr>().is_err() {
        if let Some((t, sp)) = srv(&host).await {
            (target, p) = (t, sp);
        }
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((target.as_str(), p)).await.with_context(|| format!("cannot resolve {target}"))?.collect();
    let a = addrs.iter().find(|a| a.is_ipv4()).or(addrs.first()).context("no address found")?;
    Ok((*a, host))
}

pub async fn srv(host: &str) -> Option<(String, u16)> {
    use hickory_resolver::proto::rr::RData;
    let r = hickory_resolver::TokioResolver::builder_tokio().ok()?.build().ok()?;
    let l = r.srv_lookup(format!("_minecraft._tcp.{host}.")).await.ok()?;
    let records = l.answers().iter().filter_map(|a| if let RData::SRV(s) = &a.data { Some(s) } else { None });
    let best = records.min_by_key(|s| s.priority)?;
    Some((best.target.to_utf8().trim_end_matches('.').to_string(), best.port))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PingResult {
    pub version: String,
    pub protocol: i64,
    pub online: u32,
    pub max: u32,
    pub motd: String,
    pub sample: Vec<String>,
    pub latency_ms: u64,
}

fn varint(out: &mut Vec<u8>, v: i32) {
    let mut v = v as u32;
    loop {
        if v & !0x7f == 0 {
            out.push(v as u8);
            return;
        }
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
}

async fn read_varint(s: &mut TcpStream) -> Result<i32> {
    let mut v = 0u32;
    for i in 0..5 {
        let b = s.read_u8().await?;
        v |= ((b & 0x7f) as u32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v as i32);
        }
    }
    bail!("malformed packet")
}

/// Server List Ping (Minecraft 1.7+).
pub async fn ping(address: &str) -> Result<PingResult> {
    let (addr, host) = resolve(address).await?;
    tokio::time::timeout(Duration::from_secs(6), ping_at(addr, &host)).await.context("server did not answer in time")?
}

async fn ping_at(addr: SocketAddr, host: &str) -> Result<PingResult> {
    let start = Instant::now();
    let mut s = TcpStream::connect(addr).await.context("connection refused")?;
    let latency_ms = start.elapsed().as_millis() as u64;
    let mut body = vec![0];
    varint(&mut body, -1);
    varint(&mut body, host.len() as i32);
    body.extend(host.as_bytes());
    body.extend(addr.port().to_be_bytes());
    body.push(1);
    let mut pkt = vec![];
    varint(&mut pkt, body.len() as i32);
    pkt.extend(body);
    pkt.extend([1, 0]);
    s.write_all(&pkt).await?;
    read_varint(&mut s).await?;
    if read_varint(&mut s).await? != 0 {
        bail!("not a Minecraft server");
    }
    let len = read_varint(&mut s).await?;
    if !(0..=1 << 20).contains(&len) {
        bail!("oversized status response");
    }
    let mut buf = vec![0; len as usize];
    s.read_exact(&mut buf).await?;
    let v: serde_json::Value = serde_json::from_slice(&buf)?;
    Ok(PingResult {
        version: v["version"]["name"].as_str().unwrap_or("").into(),
        protocol: v["version"]["protocol"].as_i64().unwrap_or(0),
        online: v["players"]["online"].as_u64().unwrap_or(0) as u32,
        max: v["players"]["max"].as_u64().unwrap_or(0) as u32,
        motd: flatten_text(&v["description"]),
        sample: v["players"]["sample"].as_array().map(|a| a.iter().filter_map(|p| p["name"].as_str().map(String::from)).collect()).unwrap_or_default(),
        latency_ms,
    })
}

fn flatten_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => {
            let mut out = String::new();
            let mut it = s.chars();
            while let Some(c) = it.next() {
                if c == '§' {
                    it.next();
                } else {
                    out.push(c);
                }
            }
            out
        }
        serde_json::Value::Array(a) => a.iter().map(flatten_text).collect(),
        serde_json::Value::Object(o) => o.get("text").map(flatten_text).unwrap_or_default() + &o.get("extra").map(flatten_text).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Public address as seen from the internet. Contacts api.ipify.org.
pub async fn public_ip(http: &reqwest::Client) -> Result<IpAddr> {
    Ok(http.get("https://api.ipify.org").timeout(Duration::from_secs(8)).send().await?.error_for_status()?.text().await?.trim().parse()?)
}

/// Ask an outside observer (api.mcsrvstat.us) whether the server is reachable. A computer
/// cannot prove its own reachability: many routers do not loop public addresses back.
pub async fn external_check(http: &reqwest::Client, address: &str) -> Result<bool> {
    if address.is_empty() || !address.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
        bail!("invalid address");
    }
    let v: serde_json::Value = http
        .get(format!("https://api.mcsrvstat.us/3/{address}"))
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    v["online"].as_bool().context("unexpected answer from the status service")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_ranges() {
        for (ip, p) in [("192.168.1.4", true), ("100.101.1.1", true), ("127.0.0.1", true), ("fd00::1", true), ("8.8.8.8", false), ("100.128.0.1", false), ("2001:db8::1", false)] {
            assert_eq!(is_private(ip.parse().unwrap()), p, "{ip}");
        }
    }
    #[test]
    fn motd() {
        let v = serde_json::json!({"text":"§aHi ","extra":[{"text":"there"},"!"]});
        assert_eq!(flatten_text(&v), "Hi there!");
    }
    #[tokio::test]
    async fn ping_roundtrip() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut b = [0; 256];
            let _ = s.read(&mut b).await;
            let json = br#"{"version":{"name":"1.21","protocol":767},"players":{"online":3,"max":20},"description":"x"}"#;
            let mut body = vec![0];
            varint(&mut body, json.len() as i32);
            body.extend(json);
            let mut p = vec![];
            varint(&mut p, body.len() as i32);
            p.extend(body);
            s.write_all(&p).await.unwrap();
        });
        let r = ping(&addr.to_string()).await.unwrap();
        assert_eq!((r.online, r.max, r.protocol), (3, 20, 767));
    }
}
