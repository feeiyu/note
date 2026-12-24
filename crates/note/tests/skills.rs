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
        assert!(!skill.contains("{{SHELL}}"));
        let commands: Vec<_> = skill
            .lines()
            .filter_map(|line| line.strip_prefix("    "))
            .filter(|line| line.contains(" review "))
            .collect();

        let program = release_channel::shell_argument(env!("CARGO_BIN_EXE_note"));
        let prefix = if cfg!(windows) {
            format!("& {program} review ")
        } else {
            format!("{program} review ")
        };
        let mut operations = commands
            .iter()
            .map(|cmd| {
                cmd.strip_prefix(&prefix)
                    .unwrap_or_else(|| panic!("missing executable in {cmd}"))
                    .split_whitespace()
                    .next()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        operations.sort_unstable();
        assert_eq!(
            operations,
            [
                "add",
                "changes",
                "edit",
                "finish-round",
                "list",
                "read",
                "reply",
                "resume",
                "start",
                "status"
            ]
        );
        assert_eq!(run(cli(home.path(), other.path()).arg(agent), true), result);
        fs::write(&path, "custom").unwrap();
        run(cli(home.path(), other.path()).arg(agent), false);
        assert_eq!(fs::read_to_string(path).unwrap(), "custom");
    }
    assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn installed_command_works_from_another_directory_without_path_lookup() {
    let executable = Path::new(env!("CARGO_BIN_EXE_note"));
    let home = tempfile::tempdir_in(executable.parent().unwrap()).unwrap();
    let binary = home.path().join("Note's $build (dev)");
    // A hard link gives current_exe a different name without copying the whole binary.
    fs::hard_link(executable, &binary).unwrap();
    let result = run(
        Command::new(&binary)
            .env("CODEX_HOME", home.path().join("config"))
            .args(["skills", "install", "--agent", "codex"]),
        true,
    );
    let skill = fs::read_to_string(result["path"].as_str().unwrap()).unwrap();
    let command = skill
        .lines()
        .find(|line| line.contains(" review start "))
        .unwrap();
    let output = Command::new("/bin/sh")
        .env("PATH", "")
        .env("path", "--help")
        .current_dir("/")
        .args(["-c", command])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("review start"));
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
