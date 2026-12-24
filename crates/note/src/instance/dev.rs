//! Dev doesn't forward launches. Give each GUI its own instance endpoint and
//! hold its slot for the listener's lifetime. Crashes release the file lock.
use anyhow::Result;
use std::{
    fs::{self, File, TryLockError},
    io::ErrorKind,
    path::Path,
};

pub(super) struct Slot {
    pub number: u32,
    _lock: File,
}

pub(super) fn claim() -> Result<Slot> {
    let dir = workspace::data_directory()
        .map_err(anyhow::Error::msg)?
        .join("instances");
    fs::create_dir_all(&dir)?;
    claim_in(&dir)
}

fn claim_in(dir: &Path) -> Result<Slot> {
    for number in 1..=u32::MAX {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(format!("{number}.lock")))?;
        match lock.try_lock() {
            Ok(()) => {
                return Ok(Slot {
                    number,
                    _lock: lock,
                });
            }
            Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    anyhow::bail!("no available Note Dev instance slot")
}

pub(super) fn active() -> Result<Vec<u32>> {
    let dir = workspace::data_directory()
        .map_err(anyhow::Error::msg)?
        .join("instances");
    active_in(&dir)
}

fn active_in(dir: &Path) -> Result<Vec<u32>> {
    let mut slots = Vec::new();
    // Slot files are reused, never removed; a gap in locks is not a gap in files.
    for number in 1..=u32::MAX {
        let file = match File::open(dir.join(format!("{number}.lock"))) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => break,
            Err(error) => return Err(error.into()),
        };
        match file.try_lock_shared() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => slots.push(number),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    Ok(slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_windows_can_close_out_of_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let first = claim_in(dir.path())?;
        let second = claim_in(dir.path())?;
        assert_eq!(active_in(dir.path())?, [1, 2]);
        drop(first);
        assert_eq!(active_in(dir.path())?, [2]);
        let replacement = claim_in(dir.path())?;
        assert_eq!(replacement.number, 1);
        drop((second, replacement));
        assert!(active_in(dir.path())?.is_empty());
        Ok(())
    }
}
