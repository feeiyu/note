use ::media::{MAX_IMAGE_FILE_BYTES, load_image, prepare_attachment, resolve_image};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

fn picture(format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let pixels = image::RgbImage::from_pixel(32, 16, image::Rgb([240, 80, 30]));
    if format == image::ImageFormat::Ico {
        image::DynamicImage::ImageRgb8(pixels)
            .into_rgba8()
            .write_to(&mut bytes, format)
            .unwrap();
    } else {
        pixels.write_to(&mut bytes, format).unwrap();
    }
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

/// Serve one image request without relying on a public host or a local file extension.
fn serve_image(status: &str, body: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}/asset?size=32", listener.local_addr().unwrap());
    let status = status.to_owned();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut headers = BufReader::new(&socket).lines().map(Result::unwrap);
        let request = headers.next().unwrap();
        for header in headers {
            if header.is_empty() {
                break;
            }
        }
        // No Content-Length: the reader must enforce its own byte limit.
        write!(socket, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n").unwrap();
        let _ = socket.write_all(&body);
        request
    });
    (url, server)
}

#[test]
fn remote_preview_downloads_the_query_once_and_reuses_the_decoded_image() {
    let (url, server) = serve_image("200 OK", picture(image::ImageFormat::Png));
    let mut cache = media::ImageCache::default();
    let mut retired = media::RetiredImages::default();
    assert!(cache.request(&url, None, &mut retired).unwrap().is_none());
    let job = cache.next_job().unwrap();
    let image = job.run().unwrap();
    assert_eq!(image.natural, (32, 16));
    assert_eq!(server.join().unwrap(), "GET /asset?size=32 HTTP/1.1");
    let id = image.image.id;
    assert!(cache.finish(job, Ok(image), &mut retired));
    assert_eq!(
        cache
            .request(&format!("{url}#preview"), None, &mut retired)
            .unwrap()
            .unwrap()
            .image
            .id,
        id
    );
    assert!(cache.next_job().is_none());

    // Scroll far enough to evict the decoded preview. The one-shot HTTP
    // server has already exited: a second download cannot succeed.
    cache.begin_frame();
    for index in 0..16 {
        cache
            .request(&format!("https://example.org/{index}"), None, &mut retired)
            .unwrap();
    }
    cache.begin_frame();
    assert!(cache.request(&url, None, &mut retired).unwrap().is_none());
    let job = cache.next_job().unwrap();
    let decoded_again = job.run().unwrap();
    assert_ne!(decoded_again.image.id, id);
    assert_eq!(decoded_again.natural, (32, 16));
}

#[test]
fn remote_download_follows_redirects_and_decodes_gzip() {
    // gzip-compressed "<svg/>", served without a Content-Length.
    let gzip = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\x03\xb3\x29\x2e\x4b\xd7\xb7\
                 \x03\x00\x49\xfb\xb9\xac\x06\x00\x00\x00";
    let (target, image) = serve_image("200 OK\r\nContent-Encoding: gzip", gzip.to_vec());
    let (url, redirect) = serve_image(&format!("302 Found\r\nLocation: {target}"), Vec::new());

    let bytes = media::download_image(&url.parse().unwrap()).unwrap();
    assert_eq!(bytes, b"<svg/>");
    redirect.join().unwrap();
    image.join().unwrap();
}

#[test]
fn remote_errors_reject_http_failures_invalid_images_and_unbounded_bodies() {
    for (status, bytes, expected) in [
        ("404 Not Found", picture(image::ImageFormat::Png), None),
        (
            "200 OK",
            b"<html>not an image</html>".to_vec(),
            Some("media.decode_failed"),
        ),
        (
            "200 OK",
            vec![0; MAX_IMAGE_FILE_BYTES + 1],
            Some("media.too_large"),
        ),
    ] {
        let (url, server) = serve_image(status, bytes);
        let mut cache = media::ImageCache::default();
        cache
            .request(&url, None, &mut media::RetiredImages::default())
            .unwrap();
        let err = cache.next_job().unwrap().run().err().unwrap();
        match expected {
            Some(key) => assert_eq!(err.to_string(), i18n::Message::new(key).to_string()),
            None => {
                assert!(err.to_string().contains("404"));
                assert!(!err.to_string().contains("size=32"));
            }
        }
        assert_eq!(server.join().unwrap(), "GET /asset?size=32 HTTP/1.1");
    }
}

#[test]
fn only_http_and_https_are_remote_preview_sources() {
    let mut cache = media::ImageCache::default();
    let mut retired = media::RetiredImages::default();
    for dest in [
        "ftp://example.com/pic",
        "file:///tmp/image",
        "data:image/png;base64,AA",
        "https://",
        "https://user:pass@example.com/a",
    ] {
        assert!(cache.request(dest, None, &mut retired).is_err());
    }
    assert!(cache.next_job().is_none());
    assert!(
        cache
            .request("HTTPS://example.com/image", None, &mut retired)
            .unwrap()
            .is_none()
    );
    assert!(cache.next_job().is_some());
}

fn inserted_at() -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 9, 21)
        .unwrap()
        .and_hms_opt(14, 58, 5)
        .unwrap()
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
        (image::ImageFormat::Bmp, "bmp"),
        (image::ImageFormat::Ico, "ico"),
    ] {
        let bytes = picture(format);
        let target = Path::new("assets");
        let first = prepare_attachment(&document, target, inserted_at(), &bytes).unwrap();
        let second = prepare_attachment(&document, target, inserted_at(), &bytes).unwrap();
        let assets = directory.path().join(target);
        assert_eq!(
            first.path(),
            assets.join(format!("pasted-image-20260921145805.{extension}"))
        );
        assert_eq!(
            second.path(),
            assets.join(format!("pasted-image-20260921145805-1.{extension}"))
        );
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
        assert!(prepare_attachment(&document, Path::new("assets"), inserted_at(), &bytes).is_err());
        assert!(!directory.path().join("assets").exists());
    }
    let mut large = Cursor::new(Vec::new());
    image::RgbImage::new(8193, 1)
        .write_to(&mut large, image::ImageFormat::Png)
        .unwrap();
    assert!(
        prepare_attachment(
            &document,
            Path::new("assets"),
            inserted_at(),
            &large.into_inner()
        )
        .is_err()
    );
    assert!(!directory.path().join("assets").exists());
    let blocked = directory.path().join("assets");
    std::fs::write(&blocked, b"existing user file").unwrap();
    assert!(
        prepare_attachment(
            &document,
            Path::new("assets"),
            inserted_at(),
            &picture(image::ImageFormat::Png)
        )
        .is_err()
    );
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
            Path::new("assets/nested"),
            inserted_at(),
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
