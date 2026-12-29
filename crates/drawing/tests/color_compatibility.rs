use drawing::{Arrowhead, ElementKind, FillStyle, Limits, Roundness, excalidraw, geometry};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_slice(include_bytes!(
        "../../../tests/fixtures/drawings/basic.excalidraw"
    ))
    .unwrap()
}

fn decode(value: &Value) -> Result<drawing::Scene, drawing::Error> {
    excalidraw::decode(&serde_json::to_vec(value).unwrap(), Limits::default())
}

#[test]
fn fractional_opacity_and_alpha_colors_survive_json_and_markdown() {
    for color in [
        "#AbC8",
        "#12345680",
        "#fff0",
        "#ffffff00",
        "#123f",
        "#123456ff",
    ] {
        for opacity in [0., 0.125, 50.5, 99.999, 100.] {
            let mut value = fixture();
            value["appState"]["viewBackgroundColor"] = json!(color);
            for element in value["elements"].as_array_mut().unwrap() {
                element["strokeColor"] = json!(color);
                element["backgroundColor"] = json!(color);
                element["opacity"] = json!(opacity);
            }
            let scene = decode(&value).unwrap();
            let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
            let saved: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(saved["elements"][5]["backgroundColor"], color);
            assert_eq!(saved["elements"][0]["opacity"], opacity);
            assert_eq!(
                excalidraw::decode(&bytes, Limits::default()).unwrap(),
                scene
            );

            let path = std::path::Path::new("colors.excalidraw.md");
            let bytes = drawing::file_format::encode(
                path,
                &scene,
                &drawing::file_format::Container::Json,
                Limits::default(),
            )
            .unwrap();
            let loaded = drawing::file_format::decode(path, &bytes, Limits::default()).unwrap();
            // Markdown export remaps text IDs; compare the preserved styles.
            assert_eq!(loaded.scene.settings, scene.settings);
            for (before, after) in scene.elements.iter().zip(&loaded.scene.elements) {
                assert_eq!(before.style, after.style);
            }
        }
    }
}

#[test]
fn import_clamps_opacity_but_invalid_colors_and_nonfinite_edits_still_fail() {
    for opacity in [-0.1_f64, 100.1] {
        let mut value = fixture();
        value["elements"][0]["opacity"] = json!(opacity);
        assert_eq!(
            decode(&value).unwrap().elements[0].style.opacity,
            opacity.clamp(0., 100.)
        );
    }
    let mut scene = decode(&fixture()).unwrap();
    for opacity in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        scene.elements[0].style.opacity = opacity;
        assert!(drawing::validate(&scene, Limits::default()).is_err());
    }
    for color in ["#12", "#12345", "#1234567", "#123456789", "#ggg0"] {
        for field in ["strokeColor", "backgroundColor"] {
            let mut value = fixture();
            value["elements"][0][field] = json!(color);
            assert!(decode(&value).is_err(), "{color}");
        }
        let mut value = fixture();
        value["appState"]["viewBackgroundColor"] = json!(color);
        assert!(decode(&value).is_err(), "{color}");
    }
}

#[test]
fn arrow_background_is_preserved_but_never_creates_a_filled_path() {
    // Upstream MODEL_REVISION: shape.ts generateRoughOptions returns arrow
    // options without fill; solid arrowheads use strokeColor, not backgroundColor.
    for routing in ["straight", "curved", "elbow"] {
        for head in Arrowhead::ALL {
            let mut value = fixture();
            let arrow = &mut value["elements"][5];
            arrow["points"] = json!([[0, 0], [160, 0], [160, 80], [0, 80], [0, 0]]);
            arrow["startArrowhead"] = json!(head.key());
            arrow["endArrowhead"] = json!(head.key());
            if routing == "curved" {
                arrow["roundness"] = json!({"type": 2});
            } else if routing == "elbow" {
                arrow["elbowed"] = json!(true);
            }
            let baseline = decode(&value).unwrap();
            for fill_style in ["solid", "hachure", "cross-hatch"] {
                value["elements"][5]["fillStyle"] = json!(fill_style);
                value["elements"][5]["backgroundColor"] = json!("#ff000080");
                let scene = decode(&value).unwrap();
                let arrow = &scene.elements[5];
                assert!(!drawing::linear::is_loop(arrow));
                assert!(geometry::hatch_paths(arrow).is_empty());
                assert!(!geometry::hit(
                    arrow,
                    [arrow.geometry.x + 80., arrow.geometry.y + 40.],
                    0.
                ));
                assert_eq!(
                    geometry::outline(arrow),
                    geometry::outline(&baseline.elements[5])
                );
                for start in [false, true] {
                    let markers = |element| {
                        drawing::linear::markers(element, start)
                            .into_iter()
                            .map(|m| (m.points, m.filled))
                            .collect::<Vec<_>>()
                    };
                    assert_eq!(markers(arrow), markers(&baseline.elements[5]),);
                }
                let bytes = excalidraw::encode(&scene, Limits::default()).unwrap();
                assert_eq!(
                    excalidraw::decode(&bytes, Limits::default()).unwrap(),
                    scene
                );
            }
        }
    }
}

#[test]
fn zero_alpha_fill_behaves_like_transparent_for_hits_and_hatching() {
    let scene = decode(&fixture()).unwrap();
    let mut rectangle = scene.elements[0].clone();
    rectangle.style.roundness = Some(Roundness {
        kind: 3,
        value: None,
    });
    rectangle.style.fill_style = FillStyle::Hachure;
    let center = geometry::center(&rectangle);
    for color in ["transparent", "#fff0", "#ffffff00"] {
        rectangle.style.background_color = color.into();
        assert!(!geometry::hit(&rectangle, center, 0.));
        assert!(geometry::hatch_paths(&rectangle).is_empty());
    }
    rectangle.style.background_color = "#ffffff80".into();
    assert!(geometry::hit(&rectangle, center, 0.));
    assert!(!geometry::hatch_paths(&rectangle).is_empty());
    assert!(matches!(rectangle.kind, ElementKind::Rectangle));
}
