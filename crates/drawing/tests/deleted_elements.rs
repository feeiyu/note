use std::{path::Path, sync::Arc};

use drawing::{
    Document, Limits, Scene, excalidraw,
    file_format::{self, Container},
    persistence,
};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_slice(include_bytes!(
        "../../../tests/fixtures/drawings/basic.excalidraw"
    ))
    .unwrap()
}

fn bytes(value: &Value, markdown: bool) -> Vec<u8> {
    if markdown {
        format!("# Excalidraw Data\n\n## Drawing\n```json\n{value}\n```\n").into_bytes()
    } else {
        serde_json::to_vec(value).unwrap()
    }
}

fn path(markdown: bool) -> &'static Path {
    Path::new(if markdown {
        "scene.excalidraw.md"
    } else {
        "scene.excalidraw"
    })
}

fn payload(bytes: &[u8], markdown: bool) -> Value {
    if markdown {
        let source = std::str::from_utf8(bytes).unwrap();
        serde_json::from_str(
            source
                .split("```json\n")
                .nth(1)
                .unwrap()
                .split("```")
                .next()
                .unwrap(),
        )
        .unwrap()
    } else {
        serde_json::from_slice(bytes).unwrap()
    }
}

#[test]
fn both_containers_preserve_opaque_deleted_records_and_share_editable_scenes() {
    let mut value = fixture();
    let deleted = json!({"id": "deleted", "type": "future-type", "isDeleted": true,
        "version": 12, "customData": {"keep": [1, 2]}, "frameId": "missing"});
    value["elements"]
        .as_array_mut()
        .unwrap()
        .insert(2, deleted.clone());
    let mut scenes = Vec::new();
    for markdown in [false, true] {
        let source = Arc::new(bytes(&value, markdown));
        let loaded =
            file_format::decode_shared(path(markdown), source.clone(), Limits::default()).unwrap();
        match &loaded.container {
            Container::JsonSource(s) | Container::Obsidian(s) => assert!(Arc::ptr_eq(s, &source)),
            Container::Json => panic!("missing document baseline"),
        }
        assert_eq!(loaded.scene.elements.len(), 6);
        assert!(!loaded.scene.elements.iter().any(|e| e.id == "deleted"));
        scenes.push(loaded.scene.clone());
        for destination in [false, true] {
            let saved = file_format::encode(
                path(destination),
                &loaded.scene,
                &loaded.container,
                Limits::default(),
            )
            .unwrap();
            assert_eq!(payload(&saved, destination)["elements"][2], deleted);
            let reopened =
                file_format::decode(path(destination), &saved, Limits::default()).unwrap();
            assert_eq!(reopened.scene.elements.len(), 6);
        }
    }
    assert_eq!(scenes[0], scenes[1]);
}

#[test]
fn deletion_save_undo_redo_and_repeated_save_use_one_version_rule() {
    for markdown in [false, true] {
        let loaded = file_format::decode(
            path(markdown),
            &bytes(&fixture(), markdown),
            Limits::default(),
        )
        .unwrap();
        let mut document = Document::new(loaded.scene);
        let original = document.scene().clone();
        let old = original.elements[0].clone();
        let mut changed = original.clone();
        changed.elements.remove(0);
        document.commit(changed).unwrap();
        let saved = file_format::encode(
            path(markdown),
            document.scene(),
            &loaded.container,
            Limits::default(),
        )
        .unwrap();
        let tombstone = payload(&saved, markdown)["elements"][0].clone();
        assert_eq!(tombstone["id"], old.id);
        assert_eq!(tombstone["isDeleted"], true);
        assert_eq!(tombstone["version"], old.metadata.version + 1);
        let baseline = Container::from_source(path(markdown), Arc::new(saved.clone()));
        assert_eq!(
            file_format::encode(
                path(markdown),
                document.scene(),
                &baseline,
                Limits::default()
            )
            .unwrap(),
            saved
        );
        document.undo();
        let restored = file_format::encode(
            path(markdown),
            document.scene(),
            &baseline,
            Limits::default(),
        )
        .unwrap();
        let live = payload(&restored, markdown)["elements"][0].clone();
        assert_eq!(live["isDeleted"], false);
        assert_eq!(live["version"], old.metadata.version + 2);
        let baseline = Container::from_source(path(markdown), Arc::new(restored));
        document.redo();
        let saved = file_format::encode(
            path(markdown),
            document.scene(),
            &baseline,
            Limits::default(),
        )
        .unwrap();
        assert_eq!(
            payload(&saved, markdown)["elements"][0]["version"],
            old.metadata.version + 3
        );
    }
}

#[test]
fn deletion_records_do_not_bypass_identity_flag_or_resource_budgets() {
    for markdown in [false, true] {
        let mut value = fixture();
        value["elements"][0]["isDeleted"] = json!(true);
        let limits = Limits {
            elements: 5,
            ..Limits::default()
        };
        assert!(file_format::decode(path(markdown), &bytes(&value, markdown), limits).is_err());
        value["elements"][0]["id"] = value["elements"][1]["id"].clone();
        assert!(
            file_format::decode(path(markdown), &bytes(&value, markdown), Limits::default())
                .is_err()
        );
        value["elements"][0]["id"] = json!("");
        assert!(
            file_format::decode(path(markdown), &bytes(&value, markdown), Limits::default())
                .is_err()
        );
        for flag in [json!("true"), json!(1), Value::Null] {
            let mut value = fixture();
            value["elements"][0]["isDeleted"] = flag;
            assert!(
                file_format::decode(path(markdown), &bytes(&value, markdown), Limits::default())
                    .is_err()
            );
        }
        let mut value = fixture();
        value["elements"][0]["version"] = json!(i32::MAX);
        let loaded =
            file_format::decode(path(markdown), &bytes(&value, markdown), Limits::default())
                .unwrap();
        assert!(
            file_format::encode(
                path(markdown),
                &Scene::default(),
                &loaded.container,
                Limits::default()
            )
            .is_err()
        );
    }
}

#[test]
fn json_checked_save_preserves_deletion_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.excalidraw");
    let mut value = fixture();
    value["elements"][0]["isDeleted"] = json!(true);
    let original = bytes(&value, false);
    std::fs::write(&path, &original).unwrap();
    let scene = persistence::read(&path, Limits::default()).unwrap();
    assert_eq!(scene.elements.len(), 5);
    let saved =
        persistence::save_checked(&scene, &path, Limits::default(), Some(&original)).unwrap();
    assert_eq!(payload(&saved, false)["elements"][0], value["elements"][0]);
    assert_eq!(persistence::read(&path, Limits::default()).unwrap(), scene);
    // The editable-scene codec remains strict: use file_format for document
    // records, and decode_model when every element must be represented as typed data.
    assert!(excalidraw::decode(&original, Limits::default()).is_err());
}
