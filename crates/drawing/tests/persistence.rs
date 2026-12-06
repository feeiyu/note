use drawing::{Error, Limits, Scene, excalidraw, persistence};
use std::fs;

fn scene() -> Scene {
    excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap()
}

#[test]
fn create_replace_and_reopen_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    let mut scene = scene();
    persistence::save(&scene, &path, Limits::default()).unwrap();
    assert_eq!(persistence::read(&path, Limits::default()).unwrap(), scene);
    scene.elements[0].geometry.x += 1.0;
    persistence::save(&scene, &path, Limits::default()).unwrap();
    assert_eq!(persistence::read(&path, Limits::default()).unwrap(), scene);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn checked_save_preserves_external_changes_and_handles_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    let scene = scene();
    let baseline = persistence::save_checked(&scene, &path, Limits::default(), None).unwrap();
    fs::write(&path, b"external change").unwrap();
    assert!(matches!(
        persistence::save_checked(&scene, &path, Limits::default(), Some(&baseline)),
        Err(Error::Conflict { .. })
    ));
    assert_eq!(fs::read(&path).unwrap(), b"external change");
    let saved =
        persistence::save_checked(&scene, &path, Limits::default(), Some(b"external change"))
            .unwrap();
    assert_eq!(fs::read(&path).unwrap(), saved);
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        persistence::save_checked(&scene, &path, Limits::default(), Some(&saved)),
        Err(Error::Conflict { .. })
    ));
    persistence::save_checked(&scene, &path, Limits::default(), None).unwrap();
}

#[test]
fn validation_and_output_limit_failures_preserve_original_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    fs::write(&path, b"original contents").unwrap();
    let mut scene = scene();
    scene.elements[0].geometry.width = -1.0;
    assert!(persistence::save(&scene, &path, Limits::default()).is_err());
    scene.elements[0].geometry.width = 160.0;
    assert!(matches!(
        persistence::save(
            &scene,
            &path,
            Limits {
                file_bytes: 8,
                ..Limits::default()
            }
        ),
        Err(Error::Limit { .. })
    ));
    assert_eq!(fs::read(&path).unwrap(), b"original contents");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn missing_directory_non_file_target_invalid_utf8_and_large_file_fail() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing/drawing.excalidraw");
    assert!(matches!(
        persistence::save(&scene(), &missing, Limits::default()),
        Err(Error::Io { .. })
    ));
    assert!(matches!(
        persistence::read(&missing, Limits::default()),
        Err(Error::Io { .. })
    ));
    assert!(persistence::save(&scene(), dir.path(), Limits::default()).is_err());
    assert!(persistence::read(dir.path(), Limits::default()).is_err());
    let path = dir.path().join("invalid.excalidraw");
    fs::write(&path, [0xff, 0xfe]).unwrap();
    assert!(matches!(
        persistence::read(&path, Limits::default()),
        Err(Error::Json(_))
    ));
    assert!(matches!(
        persistence::read(
            &path,
            Limits {
                file_bytes: 1,
                ..Limits::default()
            }
        ),
        Err(Error::Limit { .. })
    ));
}

#[cfg(unix)]
#[test]
fn preserve_permissions_and_refuse_leaf_symlinks_and_special_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.excalidraw");
    fs::write(&path, b"old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    persistence::save(&scene(), &path, Limits::default()).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    let link = dir.path().join("link.excalidraw");
    symlink(&path, &link).unwrap();
    let before = fs::read(&path).unwrap();
    assert!(persistence::read(&link, Limits::default()).is_err());
    assert!(persistence::save(&scene(), &link, Limits::default()).is_err());
    assert_eq!(before, fs::read(&path).unwrap());
    assert!(link.is_symlink());
    assert!(persistence::read(std::path::Path::new("/dev/null"), Limits::default()).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}
