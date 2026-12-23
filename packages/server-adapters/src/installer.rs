//! Runs a vendor installer jar and streams its real output as progress.
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use zmf_versions::Progress;

pub async fn run_java(java: &Path, args: &[&str], dir: &Path, progress: &Progress) -> Result<()> {
    let mut child = tokio::process::Command::new(java)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("starting installer")?;
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut err = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut tail = std::collections::VecDeque::new();
    let work = async {
        let (mut o, mut e) = (true, true);
        while o || e {
            let line = tokio::select! {
                l = out.next_line(), if o => { match l { Ok(Some(l)) => l, Ok(None) => { o = false; continue } Err(_) => continue } }
                l = err.next_line(), if e => { match l { Ok(Some(l)) => l, Ok(None) => { e = false; continue } Err(_) => continue } }
            };
            if line.trim().is_empty() {
                continue;
            }
            progress(line.trim(), None);
            tail.push_back(line);
            if tail.len() > 15 {
                tail.pop_front();
            }
        }
        child.wait().await
    };
    let status = tokio::time::timeout(Duration::from_secs(45 * 60), work).await.context("installer timed out")??;
    if !status.success() {
        bail!("installer failed ({status}): {}", Vec::from(tail).join("\n"));
    }
    Ok(())
}
