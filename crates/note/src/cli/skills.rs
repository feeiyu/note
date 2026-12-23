use anyhow::{Context, Result, ensure};
use clap::{Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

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

const SKILL: &str = include_str!("../../skills/note-review/SKILL.md");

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
    let mut dir = agent_home(agent)?;
    let executable = std::env::current_exe()?;
    let program =
        serde_json::to_string(executable.to_str().context("expected a UTF-8 Note path")?)?;
    let skill = SKILL.replace("{{NOTE_EXECUTABLE}}", &program);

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
    // Never follow an existing link or overwrite a user customization.
    match fs::File::create_new(&path) {
        Ok(mut file) => file.write_all(skill.as_bytes())?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let meta = path.symlink_metadata()?;
            ensure!(
                meta.is_file()
                    && meta.len() == skill.len() as u64
                    && fs::read(&path)? == skill.as_bytes(),
                "{} already exists with different content",
                path.display()
            );
        }
        Err(error) => return Err(error.into()),
    }
    Ok(json!({"success": true, "path": path, "agent": agent, "scope": "global"}))
}
