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
  note review start draft.md
  note skills install --agent codex

Use 'note help <command>' for details, or 'note -- <PATH>' to open a command name as a file."
)]
struct Cli {
    /// Files to open (omit to launch Note)
    #[arg(value_name = "PATH", value_hint = clap::ValueHint::AnyPath)]
    paths: Vec<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Review an open Markdown document in a running Note instance (Linux)
    #[command(
        subcommand,
        after_help = "Start with 'note review start PATH', then pass the returned session_id to the other commands.
Use 'note review <COMMAND> --help' for options and examples."
    )]
    Review(Review),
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
        Some(Command::Review(action)) => action.request(io::stdin().lock()).map(|request| {
            let mut response = send(&request).unwrap_or_else(failure);
            if let Some(id) = request.get("request_id") {
                response["request_id"] = id.clone();
            }
            response
        }),
    };
    let response = result.unwrap_or_else(failure);
    println!("{response}");
    std::process::exit(i32::from(response["success"] != true))
}

fn failure(error: impl std::fmt::Display) -> Value {
    json!({"success": false, "error": format!("{error:#}")})
}

#[cfg(target_os = "linux")]
fn send(request: &Value) -> Result<Value> {
    crate::review_ipc::request(request)
}

#[cfg(not(target_os = "linux"))]
fn send(_: &Value) -> Result<Value> {
    anyhow::bail!("Note review currently requires Linux")
}
