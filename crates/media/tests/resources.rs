use ::media::{MAX_IMAGE_FILE_BYTES, load_image, prepare_attachment, resolve_image};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

fn picture(format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(32, 16, image::Rgb([240, 80, 30]))
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn preserves_alpha_and_converts_rgba_to_gpui_bgra() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("color.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 80, 30, 128]))
        .save(&path)
        .unwrap();
    assert_eq!(
        load_image(&path).unwrap().image.as_bytes(0).unwrap(),
        &[30, 80, 240, 128]
    );
}

#[test]
fn bounds_raster_size_but_preserves_natural_dimensions() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("wide.png");
    image::RgbImage::new(3200, 200).save(&path).unwrap();
    let loaded = load_image(&path).unwrap();
    assert_eq!(loaded.natural, (3200, 200));
    assert_eq!(loaded.image.size(0).width.0, 1600);
    assert_eq!(loaded.image.size(0).height.0, 100);
}

#[test]
fn decode_local_images_and_reject_invalid_resources() {
    let directory = tempfile::tempdir().unwrap();
    for (name, format) in [
        ("图.png", image::ImageFormat::Png),
        ("图.jpg", image::ImageFormat::Jpeg),
        ("图.gif", image::ImageFormat::Gif),
        ("图.webp", image::ImageFormat::WebP),
    ] {
        let path = directory.path().join(name);
        std::fs::write(&path, picture(format)).unwrap();
        let loaded = load_image(&path).unwrap();
        assert_eq!(loaded.natural, (32, 16));
        assert_eq!(loaded.image.size(0).width.0, 32);
    }
    let missing = directory.path().join("missing.png");
    assert_eq!(
        load_image(&missing).err().unwrap().to_string(),
        i18n::t!("media.not_found", path = missing.display())
    );
    assert!(load_image(directory.path()).is_err());
    let invalid = directory.path().join("broken.png");
    std::fs::write(&invalid, b"not an image").unwrap();
    assert!(load_image(&invalid).is_err());
    let large = directory.path().join("large.png");
    std::fs::File::create(&large)
        .unwrap()
        .set_len(MAX_IMAGE_FILE_BYTES as u64 + 1)
        .unwrap();
    assert!(load_image(&large).is_err());
}

#[test]
fn paths_are_relative_to_document_not_process() {
    assert_eq!(
        resolve_image("./assets/图.png", Some(Path::new("/notes/test.md"))).unwrap(),
        PathBuf::from("/notes/./assets/图.png")
    );
    assert!(resolve_image("a.png", None).is_err());
    assert!(resolve_image("https://example.com/a.png", None).is_err());
    assert!(resolve_image("data:image/png;base64,AA", None).is_err());
}

#[test]
fn attachment_formats_unique_names_and_cleanup() {
    let directory = tempfile::tempdir().unwrap();
    let document = directory.path().join("中文 note.md");
    for (format, extension) in [
        (image::ImageFormat::Png, "png"),
        (image::ImageFormat::Jpeg, "jpg"),
        (image::ImageFormat::Gif, "gif"),
        (image::ImageFormat::WebP, "webp"),
    ] {
        let bytes = picture(format);
        let first = prepare_attachment(&document, &bytes).unwrap();
        let second = prepare_attachment(&document, &bytes).unwrap();
        assert_ne!(first.path(), second.path());
        assert_eq!(first.path().extension().unwrap(), extension);
        assert_eq!(std::fs::read(first.path()).unwrap(), bytes);
        let path = first.path().to_owned();
        drop(first);
        assert!(!path.exists(), "Unaccepted import must be cleaned up");
        let kept = second.commit().unwrap();
        assert_eq!(std::fs::read(kept).unwrap(), bytes);
    }
}

#[test]
fn invalid_oversized_and_unwritable_imports_leave_no_attachment() {
    let directory = tempfile::tempdir().unwrap();
    let document = directory.path().join("note.md");
    for bytes in [b"invalid".to_vec(), vec![0; MAX_IMAGE_FILE_BYTES + 1]] {
        assert!(prepare_attachment(&document, &bytes).is_err());
        assert!(!directory.path().join("assets").exists());
    }
    let mut large = Cursor::new(Vec::new());
    image::RgbImage::new(8193, 1)
        .write_to(&mut large, image::ImageFormat::Png)
        .unwrap();
    assert!(prepare_attachment(&document, &large.into_inner()).is_err());
    assert!(!directory.path().join("assets").exists());
    let blocked = directory.path().join("assets");
    std::fs::write(&blocked, b"existing user file").unwrap();
    assert!(prepare_attachment(&document, &picture(image::ImageFormat::Png)).is_err());
    assert_eq!(std::fs::read(blocked).unwrap(), b"existing user file");
}

#[cfg(unix)]
#[test]
fn attachment_directory_cannot_redirect_to_a_symlink() {
    let directory = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), directory.path().join("assets")).unwrap();
    assert!(
        prepare_attachment(
            &directory.path().join("note.md"),
            &picture(image::ImageFormat::Png)
        )
        .is_err()
    );
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}
#[test]
fn cached_image_errors_follow_the_display_language() {
    let mut cache = media::ImageCache::default();
    let mut retired = media::RetiredImages::default();
    let dir = tempfile::tempdir().unwrap();
    let document = dir.path().join("note.md");
    assert!(
        cache
            .request("missing.png", Some(&document), &mut retired)
            .unwrap()
            .is_none()
    );
    let job = cache.next_job().unwrap();
    let result = std::thread::spawn({
        let job = job.clone();
        move || job.run()
    })
    .join()
    .unwrap();
    assert!(cache.finish(job, result, &mut retired));
    for language in [i18n::Language::English, i18n::Language::SimplifiedChinese] {
        i18n::set_language(language);
        let error = cache
            .request("missing.png", Some(&document), &mut retired)
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            i18n::t!(
                "media.not_found",
                path = dir.path().join("missing.png").display()
            )
        );
        assert!(
            cache.next_job().is_none(),
            "language changes must not reload the image"
        );
    }
    i18n::set_language(i18n::Language::System);
}
