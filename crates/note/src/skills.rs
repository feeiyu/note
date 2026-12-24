use anyhow::{Context, Result, ensure};
use clap::{Subcommand, ValueEnum};
use gpui::{App, AsyncApp, PromptLevel, WindowHandle};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};
use workspace::{InstallReviewSkill, Workspace};

#[derive(Subcommand)]
pub(super) enum Skills {
    /// Install note-review globally for the current user
    #[command(after_help = "Example: note skills install --agent codex")]
    Install {
        /// Choose the agent whose skills directory will receive note-review
        #[arg(long, value_enum)]
        agent: Agent,
    },
}

#[derive(Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Agent {
    /// Codex (~/.codex or CODEX_HOME)
    Codex,
    /// Claude Code (~/.claude or CLAUDE_CONFIG_DIR)
    Claude,
    /// Other agents (~/.agents)
    Generic,
}

const SKILL: &str = include_str!("../skills/note-review/SKILL.md");

fn agent_home(agent: Agent) -> Result<PathBuf> {
    let (config_var, default) = match agent {
        Agent::Codex => (Some("CODEX_HOME"), ".codex"),
        Agent::Claude => (Some("CLAUDE_CONFIG_DIR"), ".claude"),
        Agent::Generic => (None, ".agents"),
    };
    if let Some(var) = config_var
        && let Some(value) = std::env::var_os(var).filter(|v| !v.is_empty())
    {
        let path = PathBuf::from(value);
        ensure!(path.is_absolute(), "{var} must be an absolute path");
        return Ok(path);
    }
    let home = std::env::home_dir()
        .filter(|dir| dir.is_absolute())
        .context("cannot determine the current user's home directory")?;
    Ok(home.join(default))
}

pub(super) fn install(agent: Agent) -> Result<Value> {
    match prepare(agent)? {
        Installation::Installed(path) => {
            Ok(json!({"success": true, "path": path, "agent": agent, "scope": "global"}))
        }
        Installation::Conflict { path, .. } => {
            anyhow::bail!("{} already exists with different content", path.display())
        }
    }
}

enum Installation {
    Installed(PathBuf),
    Conflict {
        path: PathBuf,
        previous: Vec<u8>,
        skill: String,
    },
}

fn prepare(agent: Agent) -> Result<Installation> {
    let mut dir = agent_home(agent)?;
    let skill = SKILL
        .replace(
            "{{SHELL}}",
            if cfg!(windows) {
                "PowerShell"
            } else {
                "a POSIX shell"
            },
        )
        .replace("{{NOTE_EXECUTABLE}}", &release_channel::cli_command()?);

    // Check the agent home itself as well as both skill directories.
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    for name in [None, Some("skills"), Some("note-review")] {
        if let Some(name) = name {
            dir.push(name);
        }
        if let Err(error) = fs::create_dir(&dir) {
            ensure!(
                error.kind() == io::ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir(),
                "cannot install into {}: {error}",
                dir.display()
            );
        }
    }
    let path = dir.join("SKILL.md");
    // Publish a complete file without following links or replacing user changes.
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    temp.write_all(skill.as_bytes())?;
    match temp.persist_noclobber(&path) {
        Ok(_) => {}
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            let meta = path.symlink_metadata()?;
            ensure!(
                meta.is_file() && meta.len() <= 1024 * 1024,
                "cannot replace {}",
                path.display()
            );
            let previous = fs::read(&path)?;
            if previous != skill.as_bytes() {
                return Ok(Installation::Conflict {
                    path,
                    previous,
                    skill,
                });
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(Installation::Installed(path))
}

fn update(path: &std::path::Path, previous: &[u8], skill: &str) -> Result<PathBuf> {
    let directory = path.parent().context("missing skill directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    temp.write_all(skill.as_bytes())?;
    // An open confirmation dialog does not lock the agent configuration.
    ensure!(
        path.symlink_metadata()?.is_file() && fs::read(path)? == previous,
        "{} changed during installation",
        path.display()
    );
    let backup = path.with_extension(format!("md.{}.bak", uuid::Uuid::new_v4()));
    fs::hard_link(path, &backup)?;
    temp.persist(path)?;
    Ok(backup)
}

pub(super) fn register(window: WindowHandle<Workspace>, cx: &mut App) {
    cx.subscribe(
        &window.entity(cx).expect("workspace window"),
        move |_, target: &InstallReviewSkill, cx| {
            let agent = match target {
                InstallReviewSkill::Codex => Agent::Codex,
                InstallReviewSkill::Claude => Agent::Claude,
                InstallReviewSkill::Generic => Agent::Generic,
            };
            cx.spawn(async move |cx| {
                let (level, title, detail) = match install_from_menu(window, agent, cx).await {
                    Ok(None) => return,
                    Ok(Some(detail)) => (
                        PromptLevel::Info,
                        i18n::t!("app_menu.skill_installed"),
                        detail,
                    ),
                    Err(error) => (
                        PromptLevel::Warning,
                        i18n::t!("app_menu.skill_failed"),
                        format!("{error:#}"),
                    ),
                };
                crate::prompt_when_available(
                    window,
                    level,
                    title,
                    &detail,
                    &[i18n::t!("common.ok")],
                    cx,
                )
                .await;
            })
            .detach();
        },
    )
    .detach();
}

async fn install_from_menu(
    window: WindowHandle<Workspace>,
    agent: Agent,
    cx: &mut AsyncApp,
) -> Result<Option<String>> {
    match cx
        .background_executor()
        .spawn(async move { prepare(agent) })
        .await?
    {
        Installation::Installed(path) => Ok(Some(i18n::display_path(&path))),
        Installation::Conflict {
            path,
            previous,
            skill,
        } => {
            let display = i18n::display_path(&path);
            let answer = crate::prompt_when_available(
                window,
                PromptLevel::Warning,
                i18n::t!("app_menu.update_skill"),
                &i18n::t!("app_menu.update_skill_detail", path = &display),
                &[
                    i18n::t!("common.cancel"),
                    i18n::t!("app_menu.backup_update"),
                ],
                cx,
            )
            .await;
            if answer != Some(1) {
                return Ok(None);
            }
            let backup = cx
                .background_executor()
                .spawn(async move { update(&path, &previous, &skill) })
                .await?;
            Ok(Some(format!(
                "{display}\n{}",
                i18n::t!("app_menu.skill_backup", path = i18n::display_path(&backup))
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmed_update_preserves_the_previous_skill_and_checks_for_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("SKILL.md");
        fs::write(&path, "custom").unwrap();
        assert!(update(&path, b"previous", "new").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "custom");
        let backup = update(&path, b"custom", "new").unwrap();
        assert_eq!(fs::read_to_string(backup).unwrap(), "custom");
        assert_eq!(fs::read_to_string(path).unwrap(), "new");
    }
}
