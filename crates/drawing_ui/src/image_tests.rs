use super::*;
use gpui::{ClipboardItem, Image, ImageFormat};
use std::collections::HashSet;
use std::io::Cursor;

fn png() -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(32, 16, image::Rgba([240, 80, 30, 128]))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

#[gpui::test]
fn clipboard_images_copy_between_scenes_and_support_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
            ImageFormat::Png,
            png(),
        )));
    });
    visual.simulate_keystrokes("ctrl-v");
    let first = editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.document.scene().elements.len(), 1);
        assert_eq!(e.document.scene().files.len(), 1);
        assert_eq!(e.selected.len(), 1);
        e.document.scene().clone()
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements.is_empty())
    });
    visual.simulate_keystrokes("ctrl-shift-z");
    visual.simulate_keystrokes("ctrl-a ctrl-c");
    visual.update(|_, cx| {
        let text = cx.read_from_clipboard().unwrap().text().unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["type"], "excalidraw/clipboard");
        assert_eq!(value["files"].as_object().unwrap().len(), 1);
    });
    editor.update(visual, |e, _| {
        e.document = drawing::Document::new(drawing::Scene::default());
    });
    visual.simulate_keystrokes("ctrl-v");
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.document.scene().elements.len(), 1);
        assert_eq!(e.document.scene().files.len(), 1);
        assert_ne!(e.document.scene().elements[0].id, first.elements[0].id);
        let bytes = drawing::excalidraw::encode(e.document.scene(), Limits::default()).unwrap();
        let loaded = drawing::excalidraw::decode(&bytes, Limits::default()).unwrap();
        assert_eq!(&loaded, e.document.scene());
    });
    visual.simulate_keystrokes("ctrl-d");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 2);
        drawing::validate(e.document.scene(), Limits::default()).unwrap();
    });
    visual.simulate_keystrokes("ctrl-a delete");
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements.is_empty());
        assert!(e.document.scene().files.is_empty());
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements.len(), 2)
    });
}

#[gpui::test]
fn element_paste_centers_at_pointer_or_viewport_and_preserves_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let source = drawing::excalidraw::decode(
        include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
        Limits::default(),
    )
    .unwrap();
    let source_bounds = drawing::geometry::union(source.elements.iter()).unwrap();
    for legacy in [false, true] {
        let bytes = if legacy {
            drawing::excalidraw::encode(&source, Limits::default())
        } else {
            drawing::excalidraw::encode_clipboard(&source, Limits::default())
        }
        .unwrap();
        visual.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(String::from_utf8(bytes).unwrap()));
        });
        for zoom in [0.5, 2.] {
            for pointer in [point(px(700.), px(400.)), point(px(-50.), px(-50.))] {
                editor.update(visual, |e, _| {
                    e.document = drawing::Document::new(drawing::Scene::default());
                    e.selected.clear();
                    e.viewport.zoom = zoom;
                    e.viewport.offset = [1500., -2200.];
                });
                visual.simulate_mouse_move(pointer, None, Default::default());
                let target = editor.read_with(visual, |e, _| {
                    e.viewport.to_scene(
                        if e.bounds.contains(&pointer) {
                            pointer
                        } else {
                            e.bounds.center()
                        },
                        e.bounds,
                    )
                });
                visual.simulate_keystrokes("ctrl-v");
                let pasted = editor.read_with(visual, |e, _| {
                    assert!(e.error.is_none(), "{:?}", e.error);
                    let scene = e.document.scene();
                    let bounds = drawing::geometry::union(scene.elements.iter()).unwrap();
                    assert!((bounds.x + bounds.width / 2. - target[0]).abs() < 1e-6);
                    assert!((bounds.y + bounds.height / 2. - target[1]).abs() < 1e-6);
                    assert!((bounds.width - source_bounds.width).abs() < 1e-6);
                    assert!((bounds.height - source_bounds.height).abs() < 1e-6);
                    assert_eq!(e.selected.len(), source.elements.len());
                    for (new, old) in scene.elements.iter().zip(&source.elements) {
                        assert_ne!(new.id, old.id);
                        let dx = target[0] - source_bounds.x - source_bounds.width / 2.;
                        let dy = target[1] - source_bounds.y - source_bounds.height / 2.;
                        assert!((new.geometry.x - old.geometry.x - dx).abs() < 1e-6);
                        assert!((new.geometry.y - old.geometry.y - dy).abs() < 1e-6);
                    }
                    drawing::validate(scene, Limits::default()).unwrap();
                    scene.clone()
                });
                visual.simulate_keystrokes("ctrl-z");
                editor.read_with(visual, |e, _| {
                    assert!(e.document.scene().elements.is_empty())
                });
                visual.simulate_keystrokes("ctrl-shift-z");
                editor.read_with(visual, |e, _| assert_eq!(e.document.scene(), &pasted));
            }
        }
    }
}

#[gpui::test]
fn failed_image_paste_does_not_mutate_document_or_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        e.paste_image(b"invalid", cx);
        assert!(e.error.is_some());
        assert!(e.document.scene().elements.is_empty());
        assert!(!e.document.can_undo());
        e.paste_image(&png(), cx);
        assert!(e.error.is_none());
        e.arrange("duplicate", cx);
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.document.scene().files.len(), 2);
    });
}

#[gpui::test]
fn rejected_element_clipboard_preserves_selection_and_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| e.paste_image(&png(), cx));
    let before = editor.read_with(visual, |e, _| {
        (e.document.scene().clone(), e.selected.clone())
    });
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(
            r#"{"type":"excalidraw/clipboard","elements":[{"type":"freedraw"}]}"#.into(),
        ));
    });
    visual.simulate_keystrokes("ctrl-v");
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_some());
        assert_eq!(e.document.scene(), &before.0);
        assert_eq!(e.selected, before.1);
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements.is_empty())
    });
}

#[gpui::test]
fn rejected_image_commit_preserves_selection_tool_and_history(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    editor.update(visual, |e, cx| {
        let mut scene = drawing::Scene::default();
        for index in 0..Limits::default().elements {
            scene.elements.push(drawing::Element::new(
                format!("shape-{index}"),
                drawing::Geometry {
                    x: 0.,
                    y: 0.,
                    width: 10.,
                    height: 10.,
                },
                drawing::ElementKind::Rectangle,
            ));
        }
        drawing::validate(&scene, Limits::default()).unwrap();
        e.document = drawing::Document::new(scene);
        e.selected = HashSet::from(["shape-0".into()]);
        let before = e.document.snapshot().state;
        let tool = e.tool;
        e.paste_image(&png(), cx);
        assert!(e.error.is_some());
        assert_eq!(e.document.snapshot().state, before);
        assert_eq!(
            e.document.scene().elements.len(),
            Limits::default().elements
        );
        assert!(e.document.scene().files.is_empty());
        assert_eq!(e.selected, HashSet::from(["shape-0".into()]));
        assert_eq!(e.tool, tool);
        assert!(!e.document.can_undo());
    });
}

#[gpui::test]
fn toolbar_imports_an_embedded_image_without_retaining_the_file_path(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("picture.png");
    std::fs::write(&path, png()).unwrap();
    let (editor, visual) = open(cx);
    button(visual, "drawing-more-tools");
    let button = visual
        .debug_bounds("drawing-insert-image")
        .unwrap()
        .center();
    visual.simulate_mouse_down(button, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(button, MouseButton::Left, Default::default());
    assert!(visual.did_prompt_for_paths());
    visual.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.multiple && !options.directories);
        Some(vec![path.clone()])
    });
    visual.run_until_parked();
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.document.scene().elements.len(), 1);
        let bytes = drawing::excalidraw::encode(e.document.scene(), Limits::default()).unwrap();
        assert!(
            !String::from_utf8(bytes.clone())
                .unwrap()
                .contains("picture.png")
        );
        drawing::excalidraw::decode(&bytes, Limits::default()).unwrap();
    });
}

fn insert_large_image(editor: &Entity<DrawingEditor>, visual: &mut VisualTestContext) {
    editor.update(visual, |e, cx| {
        e.paste_image(&png(), cx);
        let mut scene = e.document.scene().clone();
        scene.elements[0].geometry.width = 320.;
        scene.elements[0].geometry.height = 160.;
        scene.elements[0].geometry.x = 350.;
        scene.elements[0].geometry.y = 220.;
        e.commit(scene, cx);
    });
    visual.run_until_parked();
}

#[gpui::test]
fn image_panel_roundness_crop_flip_and_undo(cx: &mut TestAppContext) {
    use crate::selection::{Control, ResizeHandle};
    let (editor, visual) = open(cx);
    insert_large_image(&editor, visual);
    assert!(visual.debug_bounds("drawing-rotate-right").is_none());
    for id in [
        "drawing-roundness-round",
        "drawing-crop",
        "drawing-link",
        "drawing-flip-horizontal",
    ] {
        assert!(visual.debug_bounds(id).is_some(), "{id}");
    }
    button(visual, "drawing-roundness-round");
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements[0].style.roundness.is_some())
    });
    visual.simulate_keystrokes("shift-h");
    editor.read_with(visual, |e, _| {
        let ElementKind::Image(image) = &e.document.scene().elements[0].kind else {
            panic!()
        };
        assert_eq!(image.scale, [-1., 1.]);
    });
    button(visual, "drawing-crop");
    let handle = editor.read_with(visual, |e, _| {
        let frame = e.selection_frame().unwrap();
        assert!(
            !frame
                .controls(e.viewport.zoom)
                .iter()
                .any(|(c, _)| *c == Control::Rotate)
        );
        let (_, p) = frame
            .controls(e.viewport.zoom)
            .into_iter()
            .find(|(c, _)| *c == Control::Resize(ResizeHandle::East))
            .unwrap();
        e.viewport.to_screen(p, e.bounds)
    });
    drag(visual, handle, handle - point(px(80.), px(0.)));
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        let element = &e.document.scene().elements[0];
        assert_eq!(element.geometry.width, 240.);
        let ElementKind::Image(image) = &element.kind else {
            panic!()
        };
        assert_eq!(image.crop.as_ref().unwrap().width, 24.);
        assert_eq!(image.crop.as_ref().unwrap().x, 8.);
    });
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| assert!(e.crop_edit.is_none()));
    button(visual, "drawing-reset-crop");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].geometry.width, 320.)
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].geometry.width, 240.)
    });
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert_eq!(e.document.scene().elements[0].geometry.width, 320.)
    });
}

#[gpui::test]
fn element_links_have_isolated_input_validation_history_and_removal(cx: &mut TestAppContext) {
    cx.update(|cx| {
        // The workspace registers this global chord; an image's Ctrl+K must
        // dispatch immediately rather than waiting for a second keystroke.
        cx.bind_keys([gpui::KeyBinding::new(
            "ctrl-k ctrl-o",
            crate::EditElementLink,
            None,
        )]);
    });
    let (editor, visual) = open(cx);
    insert_large_image(&editor, visual);
    let initial = editor.read_with(visual, |e, _| e.document.scene().clone());
    visual.simulate_keystrokes("ctrl-k");
    visual.simulate_input("javascript:alert(1)");
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        assert!(e.popup.is_some());
        assert_eq!(e.document.scene(), &initial);
    });
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_input("example.com");
    visual.simulate_keystrokes("enter");
    editor.read_with(visual, |e, _| {
        assert!(e.popup.is_none());
        assert_eq!(
            e.document.scene().elements[0].attributes.link.as_deref(),
            Some("https://example.com/")
        );
        assert!(
            e.document.scene().elements[0].metadata.version > initial.elements[0].metadata.version
        );
    });
    assert!(visual.debug_bounds("drawing-open-link").is_some());
    visual.simulate_keystrokes("ctrl-z");
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements[0].attributes.link.is_none())
    });
    visual.simulate_keystrokes("ctrl-shift-z ctrl-k");
    button(visual, "drawing-remove-link");
    editor.read_with(visual, |e, _| {
        assert!(e.document.scene().elements[0].attributes.link.is_none())
    });
}

#[gpui::test]
fn crop_drag_escape_cancels_preview_without_changing_history(cx: &mut TestAppContext) {
    use crate::selection::{Control, ResizeHandle};
    let (editor, visual) = open(cx);
    insert_large_image(&editor, visual);
    button(visual, "drawing-crop");
    let (handle, state) = editor.read_with(visual, |e, _| {
        let (_, p) = e
            .selection_frame()
            .unwrap()
            .controls(e.viewport.zoom)
            .into_iter()
            .find(|(c, _)| *c == Control::Resize(ResizeHandle::East))
            .unwrap();
        (
            e.viewport.to_screen(p, e.bounds),
            e.document.snapshot().state,
        )
    });
    visual.simulate_mouse_down(handle, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        handle - point(px(80.), px(0.)),
        MouseButton::Left,
        Default::default(),
    );
    editor.read_with(visual, |e, _| assert!(e.preview.is_some()));
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(handle, MouseButton::Left, Default::default());
    editor.read_with(visual, |e, _| {
        assert!(e.preview.is_none());
        assert!(e.crop_edit.is_none());
        assert_eq!(e.document.snapshot().state, state);
    });
}
