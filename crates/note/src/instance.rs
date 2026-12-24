//! The platform endpoint carries only a rendezvous address. Both launch and
//! review have the GUI connect back with two typed channels.
mod dev;
#[cfg(unix)]
#[path = "instance/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "instance/windows.rs"]
mod platform;
mod review;

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use ipc_channel::ipc::{self, IpcOneShotServer, IpcReceiver, IpcSender};
use release_channel::{CHANNEL, Channel};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{ffi::OsString, path::PathBuf, sync::mpsc, thread, time::Duration};
use workspace::{
    ReviewOwner,
    review_protocol::{ReviewRequest, ReviewTarget},
};

pub(crate) use review::REQUEST_LIMIT;
pub use review::request;

const PREFIX: &str = "note-cli://";
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize)]
struct Handshake<Q, R, Tag = ()> {
    requests: IpcSender<Q>,
    responses: IpcReceiver<R>,
    // Unit adds no bytes to the existing launch handshake.
    tag: Tag,
}

pub enum Call {
    Open(Vec<PathBuf>, IpcSender<Result<(), String>>),
    Locate(
        ReviewTarget,
        mpsc::SyncSender<Result<Option<ReviewOwner>, &'static str>>,
    ),
    Review {
        request: Box<ReviewRequest>,
        expected: Option<ReviewOwner>,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        reply: mpsc::SyncSender<serde_json::Value>,
    },
}

/// Only a new GUI receives a queue. Dev allows parallel, independent windows.
pub fn start(paths: &[PathBuf]) -> Result<Option<Receiver<Call>>> {
    let (tx, rx) = async_channel::bounded(32);
    let slot = if CHANNEL == Channel::Dev {
        Some(dev::claim()?)
    } else {
        None
    };
    if !platform::start(paths, tx, slot)? {
        return Ok(None);
    }
    Ok(Some(rx))
}

// Only used by short-lived CLI processes. accept() has no native timeout.
fn with_timeout<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("note-cli".into())
        .spawn(move || {
            let _ = tx.send(work());
        })?;
    rx.recv_timeout(TIMEOUT).context("Note IPC timed out")?
}

fn forward(paths: &[PathBuf], send: impl FnOnce(&str) -> Result<()>) -> Result<()> {
    // Resolve against the caller's working directory and preserve native filenames.
    let paths = paths
        .iter()
        .map(|path| std::path::absolute(path).map(PathBuf::into_os_string))
        .collect::<std::io::Result<Vec<_>>>()?;
    let (server, name) = IpcOneShotServer::<Handshake<Vec<OsString>, Result<(), String>>>::new()?;
    send(&format!("{PREFIX}{name}"))?;
    with_timeout(move || {
        let (_, handshake) = server.accept()?;
        handshake.requests.send(paths)?;
        handshake.responses.recv()?.map_err(anyhow::Error::msg)
    })
}

fn channels<Q, R, Tag>(name: &str, tag: Tag) -> Result<(IpcReceiver<Q>, IpcSender<R>)>
where
    Q: Serialize + DeserializeOwned,
    R: Serialize + DeserializeOwned,
    Tag: Serialize + DeserializeOwned,
{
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
        tag,
    })?;
    Ok((rx, reply))
}

fn handle(message: &[u8], tx: &Sender<Call>) -> Result<()> {
    let url = std::str::from_utf8(message)?;
    if let Some(address) = url.strip_prefix(review::PREFIX) {
        return review::serve(address, tx);
    }
    let name = url.strip_prefix(PREFIX).context("invalid launch URL")?;
    let (rx, reply) = channels::<Vec<OsString>, _, _>(name, ())?;
    let paths = rx.try_recv_timeout(Duration::from_secs(3))?;
    let paths = paths.into_iter().map(PathBuf::from).collect();
    tx.send_blocking(Call::Open(paths, reply))
        .map_err(|_| anyhow::anyhow!("Note window closed"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
                let Call::Open(paths, reply) = rx.recv_blocking().unwrap() else {
                    panic!()
                };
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
