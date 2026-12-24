//! Private socket directories for the instance endpoint.
use anyhow::{Result, ensure};
use rustix::process::geteuid;
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
};

pub(crate) fn private_directory(path: &Path) -> Result<()> {
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(path)
        && error.kind() != ErrorKind::AlreadyExists
    {
        return Err(error.into());
    }
    check_directory(path)
}

pub(crate) fn check_directory(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.uid() == geteuid().as_raw() && meta.mode() & 0o077 == 0,
        "unsafe Note IPC directory: {}",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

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
}
