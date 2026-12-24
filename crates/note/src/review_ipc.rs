//! One private socket per running Note window. Discovery must finish before any
//! mutation: a second match, an invalid probe, or a hung window is not a miss.
use anyhow::{Context, Result, bail, ensure};
use async_channel::Sender;
use async_io::{Async, Timer};
use futures_lite::{AsyncReadExt, AsyncWriteExt, future};
use rustix::{net::sockopt::socket_peercred, process::geteuid};
use serde_json::Value;
use std::{
    fs,
    io::ErrorKind,
    net::Shutdown,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;
use workspace::review_protocol::ReviewRequest;

const REQUEST_LIMIT: u64 = 8 << 20;
const RESPONSE_LIMIT: u64 = 64 << 20;
const TIMEOUT: Duration = Duration::from_secs(15);

fn directory() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let path = base.join(format!("note-review-{}", geteuid().as_raw()));
    private_directory(&path)?;
    Ok(path)
}

fn private_directory(path: &Path) -> Result<()> {
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(path)
        && error.kind() != ErrorKind::AlreadyExists
    {
        return Err(error.into());
    }
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.uid() == geteuid().as_raw() && meta.mode() & 0o077 == 0,
        "unsafe Note review directory: {}",
        path.display()
    );
    Ok(())
}

async fn timeout<T>(duration: Duration, task: impl Future<Output = Result<T>>) -> Result<T> {
    future::or(task, async {
        Timer::after(duration).await;
        bail!("Note review timed out; check status before retrying")
    })
    .await
}

// Each direction carries one JSON object, terminated by a half-close.
async fn write(
    mut stream: &Async<UnixStream>,
    value: &impl serde::Serialize,
    limit: u64,
) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "review message exceeds {limit} bytes"
    );
    stream.write_all(&bytes).await?;
    stream.get_ref().shutdown(Shutdown::Write)?;
    Ok(())
}

async fn read<T: serde::de::DeserializeOwned>(stream: &Async<UnixStream>, limit: u64) -> Result<T> {
    let mut bytes = Vec::new();
    stream.take(limit + 1).read_to_end(&mut bytes).await?;
    ensure!(
        bytes.len() as u64 <= limit,
        "review message exceeds {limit} bytes"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

pub struct Server {
    path: PathBuf,
    listener: Async<UnixListener>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

type Call = (ReviewRequest, Sender<Value>);

impl Server {
    pub fn bind() -> Result<Self> {
        Self::bind_in(&directory()?)
    }

    fn bind_in(dir: &Path) -> Result<Self> {
        // Publish only after listen(2); otherwise a concurrent probe could
        // mistake a still-starting socket for a stale one and remove it.
        let path = dir.join(Uuid::new_v4().simple().to_string());
        let listener = Async::<UnixListener>::bind(&path)?;
        let mut server = Self { path, listener };
        fs::set_permissions(&server.path, fs::Permissions::from_mode(0o600))?;
        let published = server.path.with_extension("sock");
        fs::rename(&server.path, &published)?;
        server.path = published;
        Ok(server)
    }

    pub async fn serve(&self, tx: Sender<Call>) -> Result<()> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            if socket_peercred(stream.get_ref()).map(|peer| peer.uid) != Ok(geteuid()) {
                continue;
            }
            if let Err(error) = timeout(TIMEOUT, Self::handle(&stream, &tx)).await {
                log::debug!("Note review connection failed: {error:#}");
            }
        }
    }

    async fn handle(stream: &Async<UnixStream>, tx: &Sender<Call>) -> Result<()> {
        let request = timeout(Duration::from_secs(3), read(stream, REQUEST_LIMIT)).await?;
        let (reply, response) = async_channel::bounded(1);
        tx.send((request, reply))
            .await
            .context("Note window closed")?;
        write(stream, &response.recv().await?, RESPONSE_LIMIT).await
    }
}

pub fn request(request: &ReviewRequest) -> Result<Value> {
    let dir = directory()?;
    future::block_on(timeout(TIMEOUT, dispatch(&dir, request)))
}

async fn dispatch(dir: &Path, request: &ReviewRequest) -> Result<Value> {
    let probe = ReviewRequest::Probe(request.target());
    let mut owner = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_socket() || path.extension().is_none_or(|ext| ext != "sock") {
            continue;
        }
        let stream = match Async::<UnixStream>::connect(&path).await {
            Ok(stream) => stream,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                // A crashed instance may have left its unique socket behind.
                let _ = fs::remove_file(&path);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let response = exchange(stream, &probe).await?;
        if response["success"] != true {
            bail!("Note probe failed: {}", response["error"]);
        }
        match response["matches"]
            .as_u64()
            .context("invalid Note probe response")?
        {
            0 => {}
            1 if owner.is_none() => owner = Some(path),
            _ => bail!("multiple matching open documents; leave only one copy open in Note"),
        }
    }
    let owner = owner.context("no matching open document; open the named Markdown file in Note")?;
    exchange(Async::<UnixStream>::connect(owner).await?, request).await
}

async fn exchange(stream: Async<UnixStream>, request: &ReviewRequest) -> Result<Value> {
    ensure!(
        socket_peercred(stream.get_ref())?.uid == geteuid(),
        "unexpected Note user"
    );
    write(&stream, request, REQUEST_LIMIT).await?;
    let response: Value = read(&stream, RESPONSE_LIMIT).await?;
    ensure!(response["success"].is_boolean(), "invalid Note response");
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn refuses_shared_or_redirected_directories() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("private");
        private_directory(&dir).unwrap();
        private_directory(&dir).unwrap();
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(private_directory(&link).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_directory(&dir).is_err());
    }

    async fn mock(server: &Server, matches: u64) -> Result<Value> {
        let (tx, rx) = async_channel::bounded(1);
        future::or(
            async {
                server.serve(tx).await?;
                unreachable!()
            },
            async {
                while let Ok((request, reply)) = rx.recv().await {
                    let request = serde_json::to_value(request)?;
                    let result = if request["op"] == "probe" {
                        assert_eq!(request, json!({"op":"probe","path":"/doc.md"}));
                        json!({"success":true, "matches":matches})
                    } else {
                        assert_eq!(matches, 1, "non-owner received a mutation");
                        ensure!(request["op"] == "start");
                        json!({"success":true, "started":true})
                    };
                    reply.try_send(result)?;
                }
                bail!("server stopped")
            },
        )
        .await
    }

    #[test]
    fn only_one_matching_window_can_receive_the_real_request() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        drop(UnixListener::bind(dir.join("stale.sock")).unwrap());
        let first = Server::bind_in(dir).unwrap();
        let second = Server::bind_in(dir).unwrap();
        let request = ReviewRequest::Start {
            path: "/doc.md".into(),
            request_id: Uuid::new_v4(),
        };
        for (a, b, expected) in [(0, 0, false), (0, 1, true), (1, 1, false), (2, 0, false)] {
            let response = future::block_on(timeout(
                Duration::from_secs(2),
                future::or(
                    dispatch(dir, &request),
                    future::or(mock(&first, a), mock(&second, b)),
                ),
            ));
            if expected {
                assert_eq!(response.unwrap()["started"], true);
            } else {
                let error = response.unwrap_err().to_string();
                assert!(error.contains("matching open document"), "{error}");
            }
        }
        assert!(!dir.join("stale.sock").exists());
    }

    #[test]
    fn hung_owner_is_not_treated_as_a_miss() {
        let temp = tempfile::tempdir().unwrap();
        let _hung = Server::bind_in(temp.path()).unwrap();
        let error = future::block_on(timeout(
            Duration::from_millis(50),
            dispatch(
                temp.path(),
                &ReviewRequest::Read {
                    session_id: Uuid::new_v4(),
                },
            ),
        ))
        .unwrap_err();
        assert!(error.to_string().contains("timed out"));
    }
}
