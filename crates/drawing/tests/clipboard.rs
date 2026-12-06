use drawing::{Limits, excalidraw};
use serde_json::{Value, json};

fn payload() -> Value {
    let file: Value = serde_json::from_slice(include_bytes!(
        "../../../tests/fixtures/drawings/basic.excalidraw"
    ))
    .unwrap();
    json!({"type": "excalidraw/clipboard", "elements": file["elements"]})
}

fn decode(value: &Value) -> Result<drawing::Scene, drawing::Error> {
    excalidraw::decode_clipboard(&serde_json::to_vec(value).unwrap(), Limits::default())
}

#[test]
fn official_envelope_without_files_and_native_roundtrip() {
    let scene = decode(&payload()).unwrap();
    let bytes = excalidraw::encode_clipboard(&scene, Limits::default()).unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["type"], "excalidraw/clipboard");
    assert!(value.get("appState").is_none());
    assert_eq!(
        excalidraw::decode_clipboard(&bytes, Limits::default()).unwrap(),
        scene
    );
    assert!(excalidraw::decode(&bytes, Limits::default()).is_err());
    let legacy = excalidraw::encode(&scene, Limits::default()).unwrap();
    assert_eq!(
        excalidraw::decode_clipboard(&legacy, Limits::default()).unwrap(),
        scene
    );
}

#[test]
fn selection_detaches_external_references_only() {
    let mut value = payload();
    let element = &mut value["elements"][0];
    element["frameId"] = json!("unselected-frame");
    element["boundElements"] = json!([{"id": "unselected-arrow", "type": "arrow"}]);
    let scene = decode(&value).unwrap();
    assert!(scene.elements[0].attributes.frame_id.is_none());
    value["elements"][0]["boundElements"] = json!([{"id": scene.elements[1].id, "type": "arrow"}]);
    assert!(decode(&value).is_err());
}

#[test]
fn unsupported_and_malformed_payloads_fail_without_lossy_fallback() {
    let mut value = payload();
    value["elements"][0]["fillStyle"] = json!("zigzag");
    assert!(decode(&value).is_err());
    value = payload();
    value["futureField"] = json!(true);
    assert!(decode(&value).is_err());
    assert!(
        excalidraw::decode_clipboard(
            br#"{"type":"excalidraw/clipboard","elements":[],"elements":[]}"#,
            Limits::default()
        )
        .is_err()
    );
    let bytes = serde_json::to_vec(&payload()).unwrap();
    assert!(
        excalidraw::decode_clipboard(
            &bytes,
            Limits {
                file_bytes: bytes.len() - 1,
                ..Limits::default()
            }
        )
        .is_err()
    );
}
