//! Source RCON client. The protocol is unencrypted, so only private and VPN addresses are allowed.
use anyhow::{bail, Context, Result};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn send(s: &mut TcpStream, id: i32, kind: i32, body: &str) -> Result<()> {
    let mut p = vec![];
    p.extend((body.len() as i32 + 10).to_le_bytes());
    p.extend(id.to_le_bytes());
    p.extend(kind.to_le_bytes());
    p.extend(body.as_bytes());
    p.extend([0, 0]);
    s.write_all(&p).await?;
    Ok(())
}

async fn recv(s: &mut TcpStream) -> Result<(i32, String)> {
    let len = s.read_i32_le().await?;
    if !(10..=1 << 16).contains(&len) {
        bail!("not an RCON server");
    }
    let mut b = vec![0; len as usize];
    s.read_exact(&mut b).await?;
    let id = i32::from_le_bytes(b[0..4].try_into()?);
    Ok((id, String::from_utf8_lossy(&b[8..b.len() - 2]).into_owned()))
}

pub async fn command(host: &str, port: u16, password: &str, cmd: &str) -> Result<String> {
    let addr = tokio::net::lookup_host((host, port)).await?.next().context("cannot resolve host")?;
    if !super::is_private(addr.ip()) {
        bail!("RCON sends its password unencrypted. Connect over a LAN or VPN address instead of a public one");
    }
    tokio::time::timeout(Duration::from_secs(8), async {
        let mut s = TcpStream::connect(addr).await?;
        send(&mut s, 1, 3, password).await?;
        if recv(&mut s).await?.0 == -1 {
            bail!("RCON password rejected");
        }
        send(&mut s, 2, 2, cmd).await?;
        // A second, empty request marks the end of a multi-packet answer.
        send(&mut s, 3, 0, "").await?;
        let mut out = String::new();
        loop {
            let (id, body) = recv(&mut s).await?;
            if id == 3 {
                return Ok(out);
            }
            out += &body;
        }
    })
    .await
    .context("RCON timed out")?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn auth_and_multi_packet() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                let (id, pw) = recv(&mut s).await.unwrap();
                let ok = pw == "pw";
                send(&mut s, if ok { id } else { -1 }, 2, "").await.unwrap();
                if ok {
                    let (id, c) = recv(&mut s).await.unwrap();
                    send(&mut s, id, 0, &c).await.unwrap();
                    send(&mut s, id, 0, "+more").await.unwrap();
                    let (id, _) = recv(&mut s).await.unwrap();
                    send(&mut s, id, 0, "").await.unwrap();
                }
            }
        });
        assert_eq!(command("127.0.0.1", port, "pw", "list").await.unwrap(), "list+more");
        assert!(command("127.0.0.1", port, "no", "list").await.is_err());
        assert!(command("8.8.8.8", port, "pw", "list").await.is_err());
    }
}
