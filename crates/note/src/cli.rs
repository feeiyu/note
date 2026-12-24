mod review;
mod skills;
#[cfg(test)]
mod tests;

use anyhow::Result;
use clap::{Parser, Subcommand, error::ErrorKind};
use review::Review;
use serde_json::{Value, json};
use skills::Skills;
use std::{io, path::PathBuf};
use workspace::review_protocol::ReviewRequest;

/// Open Markdown files in Note or work with a running editor
#[derive(Parser)]
#[command(
    name = "note",
    bin_name = "note",
    version,
    max_term_width = 100,
    args_conflicts_with_subcommands = true,
    after_help = "Examples:
  note draft.md notes.md
  note review draft.md
  note review resume <SESSION>
  note skills install --agent codex

Use 'note help <command>' for details, or 'note -- <PATH>' to open a command name as a file."
)]
struct Cli {
    /// Files or folders to open in Note (omit to launch or activate the window)
    #[arg(value_name = "PATH", value_hint = clap::ValueHint::AnyPath)]
    paths: Vec<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Review an open Markdown document in a running Note instance (Linux)
    #[command(
        after_help = "Run 'note review PATH' or 'note review start PATH' to wait for a submission.
Reconnect with 'note review resume SESSION'. Use --no-wait to return immediately.
Use 'note review <COMMAND> --help' for options and examples."
    )]
    Review(Box<Review>),
    /// Manage AI agent skills
    #[command(subcommand)]
    Skills(Skills),
}

/// Only GUI invocations return. Help, errors and agent commands never initialize GPUI.
pub fn parse() -> Vec<PathBuf> {
    let cli = Cli::try_parse().unwrap_or_else(|error| match error.kind() {
        ErrorKind::DisplayHelp
        | ErrorKind::DisplayVersion
        | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => error.exit(),
        _ => {
            println!("{}", failure(error.to_string().trim_end()));
            std::process::exit(error.exit_code());
        }
    });
    let result = match cli.command {
        None => return cli.paths,
        Some(Command::Skills(Skills::Install { agent })) => skills::install(agent),
        Some(Command::Review(action)) => {
            let wait = action.waits();
            action
                .request(io::stdin().lock())
                .and_then(|request| run_review(request, wait))
        }
    };
    let response = result.unwrap_or_else(failure);
    println!("{response}");
    std::process::exit(i32::from(response["success"] != true))
}

// Keep long user think time outside the short IPC timeout. Every resume
// call is read-only and releases the socket for concurrent review commands.
fn run_review(request: ReviewRequest, wait: bool) -> Result<Value> {
    let mut response = send(&request)?;
    if let Some(id) = request.request_id() {
        response["request_id"] = json!(id);
    }
    if !wait || response["success"] != true || response.get("history_error").is_some() {
        return Ok(response);
    }
    let Some(session) = response["session_id"].as_str().map(str::to_owned) else {
        return Ok(response);
    };
    if matches!(request, ReviewRequest::Resume { .. }) && response["waiting"] != true {
        return Ok(response);
    }
    eprintln!("note review resume {session}");
    let resume = ReviewRequest::Resume {
        session_id: session.parse()?,
    };
    loop {
        if response["waiting"] == true || response["error"] == "document_busy" {
            std::thread::sleep(std::time::Duration::from_millis(600));
        }
        let mut next = send(&resume)?;
        if next["waiting"] != true && next["error"] != "document_busy" {
            if matches!(request, ReviewRequest::Start { .. }) {
                for name in ["path", "request_id", "reused"] {
                    next[name] = response[name].clone();
                }
            }
            return Ok(next);
        }
        response["waiting"] = true.into();
    }
}

fn failure(error: impl std::fmt::Display) -> Value {
    json!({"success": false, "error": format!("{error:#}")})
}

#[cfg(target_os = "linux")]
fn send(request: &ReviewRequest) -> Result<Value> {
    crate::review_ipc::request(request)
}

#[cfg(not(target_os = "linux"))]
fn send(_: &ReviewRequest) -> Result<Value> {
    anyhow::bail!("Note review currently requires Linux")
}
