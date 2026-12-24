//! Like Zed, use the platform endpoint only for discovery. The launching
//! process hosts a one-shot server. The GUI connects back with two channels.
#[cfg(unix)]
#[path = "instance/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "instance/windows.rs"]
mod platform;

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use ipc_channel::ipc::{self, IpcOneShotServer, IpcReceiver, IpcSender};
use release_channel::{CHANNEL, Channel};
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, path::PathBuf, sync::mpsc, thread, time::Duration};

const PREFIX: &str = "note-cli://";
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize)]
struct Handshake {
    requests: IpcSender<Vec<OsString>>,
    responses: IpcReceiver<Result<(), String>>,
}

pub type Open = (Vec<PathBuf>, IpcSender<Result<(), String>>);

/// Only a new GUI receives a queue. Dev allows parallel, independent windows.
pub fn start(paths: &[PathBuf]) -> Result<Option<Receiver<Open>>> {
    let (tx, rx) = async_channel::bounded(32);
    if CHANNEL != Channel::Dev && !platform::start(paths, tx)? {
        return Ok(None);
    }
    Ok(Some(rx))
}

fn forward(paths: &[PathBuf], send: impl FnOnce(&str) -> Result<()>) -> Result<()> {
    // Resolve against the caller's working directory and preserve native filenames.
    let paths = paths
        .iter()
        .map(|path| std::path::absolute(path).map(PathBuf::into_os_string))
        .collect::<std::io::Result<Vec<_>>>()?;
    let (server, name) = IpcOneShotServer::<Handshake>::new()?;
    send(&format!("{PREFIX}{name}"))?;

    // accept() itself has no timeout. Never hang the launcher on a stalled GUI.
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("note-launch".into())
        .spawn(move || {
            let exchange = || -> Result<()> {
                let (_, handshake) = server.accept()?;
                handshake.requests.send(paths)?;
                handshake.responses.recv()?.map_err(anyhow::Error::msg)
            };
            let _ = tx.send(exchange());
        })?;
    rx.recv_timeout(TIMEOUT)
        .context("running Note did not confirm launch")?
}

fn handle(message: &[u8], tx: &Sender<Open>) -> Result<()> {
    let name = std::str::from_utf8(message)?
        .strip_prefix(PREFIX)
        .context("invalid launch URL")?;
    ensure!(
        !name.is_empty() && !name.contains('\0'),
        "invalid IPC address"
    );
    #[cfg(target_os = "macos")]
    ensure!(
        name.starts_with("org.rust-lang.ipc-channel."),
        "invalid Mach service"
    );
    #[cfg(windows)]
    uuid::Uuid::parse_str(name)?;
    let client = IpcSender::connect(name.to_owned())?;
    let (requests, rx) = ipc::channel()?;
    let (reply, responses) = ipc::channel()?;
    client.send(Handshake {
        requests,
        responses,
    })?;
    let paths = rx.try_recv_timeout(Duration::from_secs(3))?;
    let paths = paths.into_iter().map(PathBuf::from).collect();
    tx.send_blocking((paths, reply))
        .map_err(|_| anyhow::anyhow!("Note window closed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_launch_skips_discovery() {
        if CHANNEL == Channel::Dev {
            assert!(start(&[]).unwrap().unwrap().is_closed());
        }
    }

    #[test]
    fn exchanges_native_paths_and_propagates_replies() -> Result<()> {
        let (tx, rx) = async_channel::bounded(1);
        assert!(handle(b"bad request", &tx).is_err());
        let mut paths = vec![PathBuf::from("笔记 1.md")];
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            paths.push(OsString::from_vec(b"invalid-\xff.md".to_vec()).into());
        }
        paths.push(std::env::current_dir()?);
        let expected = paths
            .iter()
            .map(std::path::absolute)
            .collect::<std::io::Result<Vec<_>>>()?;
        let worker = thread::spawn(move || {
            for expected in [expected, vec![]] {
                let (paths, reply): Open = rx.recv_blocking().unwrap();
                assert_eq!(paths, expected);
                reply
                    .send(if paths.is_empty() {
                        Err("closed".into())
                    } else {
                        Ok(())
                    })
                    .unwrap();
            }
        });
        let send = |url: &str| {
            let message = url.to_owned();
            let tx = tx.clone();
            thread::spawn(move || handle(message.as_bytes(), &tx).unwrap());
            Ok(())
        };
        forward(&paths, send)?;
        assert_eq!(forward(&[], send).unwrap_err().to_string(), "closed");
        worker.join().unwrap();
        Ok(())
    }
}
