use super::{Open, Sender, forward, handle};
use crate::unix_ipc::private_directory;
use anyhow::{Result, ensure};
use rustix::process::geteuid;
use std::{
    fs,
    io::ErrorKind,
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::{SocketAddr, UnixDatagram},
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

enum Socket {
    Listener(UnixDatagram),
    Client(UnixDatagram),
}

fn bind(path: &Path) -> Result<Socket> {
    let client = UnixDatagram::unbound()?;
    if client.connect(path).is_ok() {
        return Ok(Socket::Client(client));
    }
    // Serialize the probe/unlink/bind sequence only. The socket itself
    // owns the instance after this function releases the directory lock.
    let dir = fs::File::open(path.parent().unwrap())?;
    dir.lock()?;
    match client.connect(path) {
        Ok(()) => return Ok(Socket::Client(client)),
        Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
            ensure!(
                path.symlink_metadata()?.file_type().is_socket(),
                "invalid Note socket"
            );
            fs::remove_file(path)?;
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(Socket::Listener(UnixDatagram::bind(path)?))
}

fn socket_path(data_dir: &Path) -> Result<PathBuf> {
    let name = format!("note-{}.sock", release_channel::CHANNEL.name());
    let path = data_dir.join("ipc").join(&name);
    if SocketAddr::from_pathname(&path).is_ok() {
        return Ok(path);
    }
    // Long home directories can exceed sockaddr_un.sun_path, especially
    // with macOS's "Library/Application Support" prefix. Keep the fallback
    // independent of the launcher's TMPDIR and scoped to this data directory.
    let meta = data_dir.metadata()?;
    let uid = geteuid().as_raw();
    Ok(Path::new("/tmp")
        .join(format!("note-ipc-{uid}"))
        .join(format!("{:x}-{:x}-{name}", meta.dev(), meta.ino())))
}

pub(super) fn start(paths: &[PathBuf], tx: Sender<Open>) -> Result<bool> {
    let dir = workspace::data_directory().map_err(anyhow::Error::msg)?;
    fs::create_dir_all(&dir)?;
    let path = socket_path(&dir)?;
    private_directory(path.parent().unwrap())?;
    let listener = match bind(&path)? {
        Socket::Client(socket) => {
            socket.set_write_timeout(Some(Duration::from_secs(3)))?;
            forward(paths, |url| {
                socket.send(url.as_bytes())?;
                Ok(())
            })?;
            return Ok(false);
        }
        Socket::Listener(socket) => socket,
    };
    thread::Builder::new()
        .name("note-instance".into())
        .spawn(move || {
            let mut buf = [0; 1024];
            while let Ok(len) = listener.recv(&mut buf) {
                if let Err(error) = handle(&buf[..len], &tx) {
                    log::warn!("Note launch request failed: {error:#}");
                }
            }
        })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_application_support_paths_get_distinct_short_addresses() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let support = temp
            .path()
            .join("a".repeat(110))
            .join("Library/Application Support");
        let first = support.join("note");
        let second = support.join("note-preview");
        fs::create_dir_all(&first)?;
        fs::create_dir_all(&second)?;
        let path = socket_path(&first)?;
        SocketAddr::from_pathname(&path)?;
        assert_eq!(path, socket_path(&first)?);
        assert_ne!(path, socket_path(&second)?);
        Ok(())
    }

    #[test]
    fn live_socket_receives_launches_and_stale_socket_is_replaced() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("note-stable.sock");
        let Socket::Listener(listener) = bind(&path)? else {
            panic!()
        };
        let Socket::Client(client) = bind(&path)? else {
            panic!()
        };
        client.send(b"hello")?;
        let mut buf = [0; 5];
        listener.recv(&mut buf)?;
        assert_eq!(&buf, b"hello");
        drop((listener, client));
        assert!(matches!(bind(&path)?, Socket::Listener(_)));
        Ok(())
    }

    #[test]
    fn never_unlinks_a_regular_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("note-stable.sock");
        fs::write(&path, b"keep")?;
        assert!(bind(&path).is_err());
        assert_eq!(fs::read(&path)?, b"keep");
        Ok(())
    }
}
