use serde_json::Value;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_note"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .args(args)
        .output()
        .unwrap()
}

fn help(args: &[&str]) -> String {
    let out = run(args);
    assert!(out.status.success(), "{args:?} {out:?}");
    assert!(out.stderr.is_empty(), "{args:?} {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn shows_help_and_version_without_a_desktop() {
    for arg in ["-h", "--help", "help"] {
        let root = help(&[arg]);
        for expected in ["[PATH]", "review", "skills", "--version"] {
            assert!(root.contains(expected), "{root}");
        }
    }
    for arg in ["--version", "-V"] {
        assert_eq!(
            help(&[arg]).trim(),
            concat!("note ", env!("CARGO_PKG_VERSION"))
        );
    }
    let install = help(&["skills", "install", "--help"]);
    for expected in ["--agent", "codex", "claude", "generic", "globally"] {
        assert!(install.contains(expected), "{install}");
    }
    assert!(!install.contains("--scope"));
    assert!(help(&["skills", "-h"]).contains("install"));
}

#[test]
fn documents_each_review_operation() {
    let commands = help(&["review", "--help"]);
    for op in [
        "start",
        "resume",
        "finish-round",
        "read",
        "list",
        "status",
        "changes",
        "add",
        "edit",
        "reply",
    ] {
        assert!(commands.contains(op));
        let page = help(&["review", op, "--help"]);
        assert!(
            page.contains(&format!("Usage: note review {op} ")),
            "{page}"
        );
        assert!(page.contains(if op == "start" { "<PATH>" } else { "<SESSION>" }));
    }
    let edit = help(&["help", "review", "edit"]);
    assert_eq!(edit, help(&["review", "edit", "--help"]));
    for expected in [
        "--thread-id",
        "--request-revision",
        "--document-revision",
        "--edits",
        "--json",
        "old_text",
        "new_text",
    ] {
        assert!(edit.contains(expected), "{edit}");
    }
}

#[test]
fn invalid_arguments_report_actionable_json_errors() {
    for (args, expected) in [
        (&["review", "edti"][..], "edit"),
        (&["review", "read", "not-a-session"], "<SESSION>"),
        (
            &["review", "edit", "00000000-0000-4000-8000-000000000001"],
            "--edits",
        ),
        (&["skills", "install"], "--agent"),
        (&["skills", "install", "--agent", "cdex"], "codex"),
    ] {
        let out = run(args);
        assert!(!out.status.success(), "{args:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["success"], false);
        assert!(
            result["error"].as_str().unwrap().contains(expected),
            "{result}"
        );
    }
}
