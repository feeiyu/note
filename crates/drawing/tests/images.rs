use drawing::{
    Element, ElementKind, Geometry, Image, ImageStatus, Limits, Scene, images, relations,
};
use std::{collections::HashSet, io::Cursor};

fn png() -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 4, image::Rgba([255, 0, 0, 128]))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

fn scene() -> Scene {
    let mut scene = Scene::default();
    scene.files.insert(
        "asset".into(),
        images::ImageData::parse(png())
            .unwrap()
            .resource("asset")
            .unwrap(),
    );
    scene.elements.push(Element::new(
        "picture",
        Geometry {
            x: 10.,
            y: 20.,
            width: 80.,
            height: 40.,
        },
        ElementKind::Image(Image {
            file_id: Some("asset".into()),
            status: ImageStatus::Saved,
            scale: [1., 1.],
            crop: None,
        }),
    ));
    scene
}

#[test]
fn embedded_images_round_trip_and_hit_their_interior_after_rotation() {
    let mut scene = scene();
    scene.elements[0].angle = 0.7;
    let bytes = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
        scene
    );
    assert!(drawing::geometry::hit(&scene.elements[0], [50., 40.], 1.));
    assert!(!drawing::geometry::hit(
        &scene.elements[0],
        [1000., 40.],
        1.
    ));
    assert!(!scene.elements[0].is_text_container());
    assert!(scene.elements[0].is_bindable());
}

#[test]
fn clipboard_extract_duplicate_and_delete_keep_resources_consistent() {
    let scene = scene();
    let selected = HashSet::from(["picture".to_owned()]);
    let extracted = relations::extract(&scene, &selected);
    assert_eq!(extracted.files, scene.files);
    let mut index = 0;
    let copied = relations::duplicate(&extracted, || {
        index += 1;
        format!("new-{index}")
    });
    let ElementKind::Image(image) = &copied.elements[0].kind else {
        panic!()
    };
    let id = image.file_id.as_ref().unwrap();
    assert_ne!(id, "asset");
    assert_eq!(copied.files[id]["id"], *id);
    assert_eq!(
        images::ImageData::from_resource(&copied.files[id])
            .unwrap()
            .bytes(),
        png()
    );
    let mut merged = scene.clone();
    merged.elements.extend(copied.elements);
    merged.files.extend(copied.files);
    drawing::validate(&merged, Limits::default()).unwrap();
    relations::remove(&mut merged, &selected);
    assert!(!merged.files.contains_key("asset"));
    assert_eq!(merged.files.len(), 1);
    drawing::validate(&merged, Limits::default()).unwrap();
}

#[test]
fn repeated_4k_pixels_are_not_an_import_or_save_budget() {
    let mut output = Cursor::new(Vec::new());
    image::RgbaImage::new(3840, 2160)
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    let data = images::ImageData::parse(output.into_inner()).unwrap();
    let mut board = scene();
    board.files["asset"] = data.resource("asset").unwrap();
    for n in 1..=3 {
        let mut copy = board.elements[0].clone();
        copy.id = format!("image-{n}");
        if n == 3 {
            let ElementKind::Image(i) = &mut copy.kind else {
                unreachable!()
            };
            i.file_id = Some("second".into());
            let mut second = board.files["asset"].clone();
            second["id"] = "second".into();
            board.files.insert("second".into(), second);
        }
        board.elements.push(copy);
    }
    let limits = Limits::default();
    let bytes = drawing::excalidraw::encode(&board, limits).unwrap();
    assert_eq!(drawing::excalidraw::decode(&bytes, limits).unwrap(), board);
}

#[test]
fn oversized_images_roundtrip_without_becoming_decode_jobs_on_import() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut wide = Cursor::new(Vec::new());
    image::RgbaImage::new(8193, 1)
        .write_to(&mut wide, image::ImageFormat::Png)
        .unwrap();
    for data in [wide.into_inner(), vec![0; images::MAX_IMAGE_BYTES + 1]] {
        let mut board = scene();
        board.files["asset"]["dataURL"] =
            format!("data:image/png;base64,{}", STANDARD.encode(data)).into();
        let limits = Limits::default();
        let bytes = drawing::excalidraw::encode_clipboard(&board, limits).unwrap();
        let restored = drawing::excalidraw::decode_clipboard(&bytes, limits).unwrap();
        assert_eq!(restored.files, board.files);
        assert!(matches!(
            images::ImageData::from_resource(&restored.files["asset"]),
            Err(drawing::Error::Limit { .. })
        ));
    }
}

#[test]
fn invalid_and_remote_rasters_fail_to_decode_without_blocking_scene_io() {
    let original = scene();
    for url in [
        "https://example.com/image.png",
        "file:///private.png",
        "data:image/png;base64,AA==",
    ] {
        let mut scene = original.clone();
        scene.files["asset"]["dataURL"] = url.into();
        assert!(images::ImageData::from_resource(&scene.files["asset"]).is_err());
        let bytes = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
        assert_eq!(
            drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
            scene
        );
    }
    let mut missing = original.clone();
    missing.files.clear();
    drawing::validate(&missing, Limits::default()).unwrap();
    let mut flipped = original.clone();
    let ElementKind::Image(image) = &mut flipped.elements[0].kind else {
        panic!()
    };
    image.scale = [0., 1.];
    assert!(drawing::validate(&flipped, Limits::default()).is_err());
    let mut wrong_mime = original.clone();
    wrong_mime.files["asset"]["mimeType"] = "image/jpeg".into();
    drawing::validate(&wrong_mime, Limits::default()).unwrap();
    assert!(images::ImageData::from_resource(&wrong_mime.files["asset"]).is_err());
    assert!(images::ImageData::parse(b"not an image".as_slice()).is_err());
    assert!(
        drawing::validate(
            &original,
            Limits {
                file_bytes: 16,
                ..Limits::default()
            }
        )
        .is_err()
    );
}

#[test]
fn image_insert_delete_undo_redo_preserve_embedded_bytes() {
    let mut document = drawing::Document::new(Scene::default());
    document.commit(scene()).unwrap();
    let original = document.scene().clone();
    let mut removed = original.clone();
    relations::remove(&mut removed, &HashSet::from(["picture".to_owned()]));
    document.commit(removed).unwrap();
    assert!(document.scene().files.is_empty());
    document.undo();
    assert_eq!(document.scene(), &original);
    document.redo();
    assert!(document.scene().files.is_empty());
}

#[test]
fn cropped_flipped_rounded_linked_images_roundtrip_and_uncrop_without_moving_pixels() {
    for angle in [0., 0.7] {
        for scale in [[1., 1.], [-1., 1.], [1., -1.], [-1., -1.]] {
            let mut scene = scene();
            let element = &mut scene.elements[0];
            element.angle = angle;
            element.style.roundness = drawing::Roundness::for_kind(&element.kind);
            element.attributes.link = Some("https://example.com/image".into());
            let ElementKind::Image(image) = &mut element.kind else {
                panic!()
            };
            image.scale = scale;
            let original = element.clone();
            images::crop(element, [8., 4.], [-1., -1.], [20., 10.]);
            let bytes = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
            assert_eq!(
                drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
                scene
            );
            let crop = match &scene.elements[0].kind {
                ElementKind::Image(i) => i.crop.as_ref().unwrap(),
                _ => panic!(),
            };
            assert_eq!(crop.width, 6.);
            assert_eq!(crop.height, 3.);
            assert_eq!(crop.x, if scale[0] > 0. { 2. } else { 0. });
            assert_eq!(crop.y, if scale[1] > 0. { 1. } else { 0. });
            images::uncrop(&mut scene.elements[0]);
            let g = &scene.elements[0].geometry;
            assert!((g.x - original.geometry.x).abs() < 1e-8);
            assert!((g.y - original.geometry.y).abs() < 1e-8);
            assert_eq!(g.width, original.geometry.width);
            assert_eq!(g.height, original.geometry.height);
            let selected = HashSet::from([original.id.clone()]);
            for vertical in [false, true] {
                images::flip(&mut scene, &selected, vertical);
                images::flip(&mut scene, &selected, vertical);
                assert!((scene.elements[0].angle - original.angle).abs() < 1e-8);
                assert_eq!(scene.elements[0].kind, original.kind);
            }
        }
    }
}

#[test]
fn image_bindings_follow_crop_transform_and_copy_and_detach_on_delete() {
    let mut scene = scene();
    let binding = relations::bind_to(&scene.elements[0], [90., 40.]);
    scene.elements.push(Element::new(
        "arrow",
        Geometry {
            x: 95.,
            y: 40.,
            width: 100.,
            height: 0.,
        },
        ElementKind::Arrow {
            points: vec![[0., 0.], [100., 0.]],
            heads: Default::default(),
            start_binding: Some(binding),
            end_binding: None,
            elbow: None,
        },
    ));
    relations::sync(&mut scene);
    let before = drawing::linear::endpoints(&scene.elements[1]).unwrap();
    let selected = HashSet::from(["picture".to_owned()]);
    relations::transform(&mut scene, &selected, [0., 0.], [1.5, 1.5], [40., 20.]);
    relations::rotate(&mut scene, &selected, 0.4);
    images::crop(&mut scene.elements[0], [8., 4.], [1., 0.], [-15., 0.]);
    relations::sync(&mut scene);
    assert_ne!(
        before,
        drawing::linear::endpoints(&scene.elements[1]).unwrap()
    );
    let bytes = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
        scene
    );
    let selection = HashSet::from(["picture".into(), "arrow".into()]);
    let mut id = 0;
    let copied = relations::duplicate(&relations::extract(&scene, &selection), || {
        id += 1;
        format!("copy-{id}")
    });
    drawing::validate(&copied, Limits::default()).unwrap();
    let ElementKind::Arrow { start_binding, .. } = &copied.elements[1].kind else {
        panic!()
    };
    assert_eq!(
        start_binding.as_ref().unwrap().element_id,
        copied.elements[0].id
    );
    relations::remove(&mut scene, &selected);
    let ElementKind::Arrow { start_binding, .. } = &scene.elements[0].kind else {
        panic!()
    };
    assert!(start_binding.is_none());
}

#[test]
fn crop_bounds_and_link_schemes_are_checked_before_committing() {
    let mut scene = scene();
    images::crop(&mut scene.elements[0], [8., 4.], [1., 1.], [-1000., -1000.]);
    drawing::validate(&scene, Limits::default()).unwrap();
    let ElementKind::Image(image) = &mut scene.elements[0].kind else {
        panic!()
    };
    image.crop.as_mut().unwrap().x = 9.;
    assert!(drawing::validate(&scene, Limits::default()).is_err());
    for link in [
        "https://example.com",
        "http://example.com/p?q=1",
        "mailto:test@example.com",
    ] {
        drawing::links::validate(link).unwrap();
    }
    for link in [
        "javascript:alert(1)",
        "file:///tmp/private",
        "data:text/html,hello",
        "https://user:password@example.com",
        "https://example.com/\n",
    ] {
        assert!(drawing::links::validate(link).is_err(), "{link}");
    }
    assert_eq!(
        drawing::links::normalize("example.com").as_deref(),
        Some("https://example.com/")
    );
}

#[test]
fn crop_pan_keeps_frame_fixed_and_inert_official_image_styles_are_preserved() {
    let mut scene = scene();
    images::crop(&mut scene.elements[0], [8., 4.], [1., 0.], [-40., 0.]);
    let bounds = scene.elements[0].geometry.clone();
    images::pan_crop(&mut scene.elements[0], [-20., 0.]);
    let ElementKind::Image(image) = &scene.elements[0].kind else {
        panic!()
    };
    assert_eq!(image.crop.as_ref().unwrap().x, 2.);
    assert_eq!(scene.elements[0].geometry, bounds);
    images::pan_crop(&mut scene.elements[0], [-1e6, 0.]);
    let ElementKind::Image(image) = &scene.elements[0].kind else {
        panic!()
    };
    assert_eq!(image.crop.as_ref().unwrap().x, 4.);
    scene.elements[0].style.fill_style = drawing::FillStyle::Hachure;
    scene.elements[0].style.roughness = 1.;
    let encoded = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&encoded, Limits::default()).unwrap(),
        scene
    );
}

#[test]
fn links_on_non_image_elements_roundtrip_beyond_eight_mib() {
    let mut scene = scene();
    scene.files.clear();
    scene.elements[0].kind = ElementKind::Rectangle;
    scene.elements[0].attributes.link = Some("https://example.com/".into());
    let encoded = drawing::excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        drawing::excalidraw::decode(&encoded, Limits::default()).unwrap(),
        scene
    );
    let mut element = scene.elements.pop().unwrap();
    element.attributes.link = Some(format!("https://example.com/{}", "a".repeat(4000)));
    for i in 0..2048 {
        element.id = format!("linked-{i}");
        scene.elements.push(element.clone());
    }
    let mut document = drawing::Document::new(Scene::default());
    assert!(document.commit(scene).unwrap());
    let bytes = drawing::excalidraw::encode(document.scene(), Limits::default()).unwrap();
    assert!(bytes.len() > 8 * 1024 * 1024);
    assert_eq!(
        &drawing::excalidraw::decode(&bytes, Limits::default()).unwrap(),
        document.scene()
    );
    assert!(document.can_undo());
}
