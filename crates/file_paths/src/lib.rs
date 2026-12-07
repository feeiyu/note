use std::{
    io,
    path::{Path, PathBuf},
};

/// Compare destinations for an atomic replacement, not their display strings.
/// Run on an I/O worker: pickers may return an alias of the open document.
pub fn same_save_target(source: Option<&Path>, target: &Path) -> io::Result<bool> {
    let Some(source) = source else {
        return Ok(false);
    };
    Ok(source == target || destination(source)? == destination(target)?)
}

fn destination(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let path = std::path::absolute(path)?;
            // A new (or externally deleted) file has no handle yet. Resolve
            // its parent when possible so alternate directory spellings agree.
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                match parent.canonicalize() {
                    Ok(parent) => return Ok(parent.join(name)),
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            Ok(path)
        }
        result => result,
    }
}

#[test]
fn aliases_match_before_and_after_the_file_exists() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.md");
    let child = dir.path().join("child");
    std::fs::create_dir(&child).unwrap();
    let alias = child.join("..").join("note.md");
    assert!(same_save_target(Some(&file), &alias).unwrap());
    std::fs::write(&file, "source").unwrap();
    assert!(same_save_target(Some(&file), &alias).unwrap());
    assert!(!same_save_target(Some(&file), &dir.path().join("copy.md")).unwrap());
    #[cfg(windows)]
    {
        // canonicalize returns the verbatim spelling a tab can hold; the
        // picker may instead return the ordinary drive or UNC spelling.
        let canonical = file.canonicalize().unwrap();
        let raw = canonical.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
        let ordinary = raw
            .strip_prefix(r"UNC\")
            .map_or_else(|| raw.to_owned(), |unc| format!(r"\\{unc}"));
        assert!(same_save_target(Some(&canonical), Path::new(&ordinary)).unwrap());
    }
}
