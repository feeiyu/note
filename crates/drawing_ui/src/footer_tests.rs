use super::*;
use chrono::{Local, TimeZone};
use drawing::{Element, Geometry};

#[gpui::test]
fn sticky_footer_survives_pasting_excalidraw_clipboard(cx: &mut TestAppContext) {
    let (editor, visual) = open(cx);
    let created = Local
        .with_ymd_and_hms(2025, 9, 7, 12, 0, 0)
        .single()
        .unwrap()
        .timestamp_millis() as u64;
    let mut note = Element::new(
        "web-note",
        Geometry {
            x: 0.,
            y: 0.,
            width: 250.,
            height: 250.,
        },
        ElementKind::sticky_note(250.),
    );
    note.metadata.created = Some(created);
    note.metadata.updated = created + 86_400_000;
    note.style.background_color = "#ffdf6b".into();
    let mut undated = note.clone();
    undated.id = "legacy-note".into();
    undated.geometry.x = 280.;
    undated.metadata.created = None;
    let source = drawing::Scene {
        elements: vec![note, undated],
        ..Default::default()
    };
    let limits = Limits::default();
    let payload = drawing::excalidraw::encode_clipboard(&source, limits).unwrap();
    visual.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            String::from_utf8(payload).unwrap(),
        ));
    });
    visual.simulate_keystrokes("ctrl-v");
    editor.read_with(visual, |e, _| {
        assert!(e.error.is_none(), "{:?}", e.error);
        let scene = e.document.scene();
        assert_eq!(scene.elements.len(), 2);
        assert_ne!(scene.elements[0].id, "web-note");
        let bytes = drawing::excalidraw::encode(scene, limits).unwrap();
        let reopened = drawing::excalidraw::decode(&bytes, limits).unwrap();
        for saved in [scene, &reopened] {
            assert_eq!(saved.elements[0].metadata.created, Some(created));
            assert_eq!(
                crate::sticky_note::footer_text(&saved.elements[0], 2026).as_deref(),
                Some("7 Sep 2025")
            );
            assert_eq!(
                crate::sticky_note::footer_text(&saved.elements[1], 2026),
                None
            );
        }
    });
}

#[gpui::test]
fn sticky_footer_matches_official_date_and_geometry_rules(cx: &mut TestAppContext) {
    let (_, visual) = open(cx);
    let mut note = Element::new(
        "note",
        Geometry {
            x: 100.,
            y: 200.,
            width: 250.,
            height: 250.,
        },
        ElementKind::sticky_note(250.),
    );
    let text = crate::sticky_note::footer_text;
    assert_eq!(text(&note, 2026), None);
    note.metadata.created = Some(
        Local
            .with_ymd_and_hms(2025, 9, 7, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64,
    );
    assert_eq!(text(&note, 2025).as_deref(), Some("7 Sep"));
    assert_eq!(text(&note, 2026).as_deref(), Some("7 Sep 2025"));
    note.geometry.width = 111.;
    assert_eq!(text(&note, 2026).as_deref(), Some("7 Sep"));
    note.geometry.width = 112.;
    assert_eq!(text(&note, 2026).as_deref(), Some("7 Sep 2025"));
    note.geometry.width = 74.;
    assert_eq!(text(&note, 2026), None);
    note.geometry.width = 250.;
    note.style.stroke_color = "#1971c2".into();
    note.style.opacity = 40.;
    visual.update(|window, _| {
        let label = crate::sticky_note::footer(&note, 2026, window).unwrap();
        assert!((label.geometry.x + label.geometry.width - 334.).abs() < 1e-6);
        let baseline = f32::from(crate::render::text_baseline(
            drawing::FontFamily::Helvetica,
            px(12.),
            px(15.),
        )) as f64;
        assert!((label.geometry.y + baseline - 436.).abs() < 1e-6);
        assert_eq!(label.style.stroke_color, note.style.stroke_color);
        assert_eq!(label.style.opacity, 40.);
        note.angle = std::f64::consts::FRAC_PI_2;
        let rotated = crate::sticky_note::footer(&note, 2026, window).unwrap();
        let expected = drawing::geometry::rotate_point(
            drawing::geometry::center(&label),
            drawing::geometry::center(&note),
            note.angle,
        );
        assert_eq!(drawing::geometry::center(&rotated), expected);
        assert_eq!(rotated.angle, note.angle);
    });
    note.metadata.created = Some(u64::MAX);
    assert_eq!(text(&note, 2026), None);
}
