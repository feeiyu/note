// Unix instance endpoints can be isolated just by changing the data root.
#![cfg(unix)]

use std::{fs, process::Command};

#[test]
fn missing_gui_never_starts_an_instance_or_discards_the_request_id() {
    let root = tempfile::tempdir().unwrap();
    let doc = root.path().join("draft.md");
    fs::write(&doc, "untouched").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_note"))
        .env("HOME", root.path())
        .env("XDG_DATA_HOME", root.path())
        .env("XDG_RUNTIME_DIR", root.path())
        .args(["review", "start"])
        .arg(&doc)
        .arg("--no-wait")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["success"], false);
    assert!(result.get("outcome").is_none());
    assert!(uuid::Uuid::parse_str(result["request_id"].as_str().unwrap()).is_ok());
    assert_eq!(fs::read_to_string(doc).unwrap(), "untouched");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}
