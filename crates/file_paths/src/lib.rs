use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
};

/// Explorer expects ordinary drive and share paths, not the verbatim paths
/// returned by Windows canonicalization. Keep the original for filesystem I/O.
pub fn windows_shell_path(path: &Path) -> Cow<'_, Path> {
    let Some(rest) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) else {
        return Cow::Borrowed(path);
    };
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Cow::Owned(PathBuf::from(format!(r"\\{share}")));
    }
    if rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && rest.get(1..3) == Some(r":\")
    {
        return Cow::Borrowed(Path::new(rest));
    }
    // Other namespaces (e.g. Volume{GUID}) have no ordinary drive spelling.
    Cow::Borrowed(path)
}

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
fn windows_shell_paths_preserve_the_drive_or_network_share() {
    for (path, expected) in [
        (r"\\?\C:\笔记\a.md", r"C:\笔记\a.md"),
        (r"\\?\UNC\server\share\a", r"\\server\share\a"),
        (r"C:\a", r"C:\a"),
        (r"\\server\share", r"\\server\share"),
        (r"\\?\Volume{abc}\a", r"\\?\Volume{abc}\a"),
        (r"\\.\pipe\name", r"\\.\pipe\name"),
    ] {
        assert_eq!(windows_shell_path(Path::new(path)).as_os_str(), expected);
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
        let ordinary = windows_shell_path(&canonical);
        assert_ne!(ordinary.as_os_str(), canonical.as_os_str());
        assert!(same_save_target(Some(&canonical), &ordinary).unwrap());
    }
}
