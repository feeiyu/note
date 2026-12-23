use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn cli(home: &Path, project: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_note"));
    cmd.current_dir(project)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("CODEX_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .args(["skills", "install", "--agent"]);
    cmd
}

fn run(cmd: &mut Command, success: bool) -> Value {
    let out = cmd.output().unwrap();
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.success(), success, "{result}");
    assert_eq!(result["success"], success);
    result
}

#[test]
fn installs_globally_and_preserves_user_changes_across_projects() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    for (agent, base) in [
        ("codex", ".codex"),
        ("generic", ".agents"),
        ("claude", ".claude"),
    ] {
        let path = home.path().join(base).join("skills/note-review/SKILL.md");
        let result = run(cli(home.path(), project.path()).arg(agent), true);
        assert_eq!(result["scope"], "global");
        assert_eq!(result["path"], serde_json::json!(path));
        let skill = fs::read_to_string(&path).unwrap();
        assert!(skill.contains("name: note-review"));
        assert!(!skill.contains("{{NOTE_EXECUTABLE}}"));
        assert_eq!(run(cli(home.path(), other.path()).arg(agent), true), result);
        fs::write(&path, "custom").unwrap();
        run(cli(home.path(), other.path()).arg(agent), false);
        assert_eq!(fs::read_to_string(path).unwrap(), "custom");
    }
    assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
}

#[test]
fn respects_agent_configuration_and_rejects_project_scope() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    for (agent, key) in [("codex", "CODEX_HOME"), ("claude", "CLAUDE_CONFIG_DIR")] {
        let root = home.path().join("custom configuration").join(agent);
        run(
            cli(home.path(), project.path()).arg(agent).env(key, &root),
            true,
        );
        assert!(root.join("skills/note-review/SKILL.md").is_file());
        run(
            cli(home.path(), project.path())
                .arg(agent)
                .env(key, "relative"),
            false,
        );
    }
    run(
        cli(home.path(), project.path()).args(["codex", "--scope", "project"]),
        false,
    );
    run(cli(home.path(), project.path()).arg("unknown"), false);
    assert!(!home.path().join(".codex").exists());
    assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_skill_directories() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(project.path(), home.path().join(".codex")).unwrap();
    run(cli(home.path(), project.path()).arg("codex"), false);
    assert!(!project.path().join("skills").exists());
}
