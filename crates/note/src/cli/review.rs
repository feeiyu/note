use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use editor::ReviewEdit;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::{fs, io::Read, path::PathBuf};
use uuid::Uuid;

#[derive(Args)]
pub(super) struct InputOptions {
    /// Read fields from a JSON object on stdin (snake_case keys, no duplicate flags)
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub(super) struct Session {
    /// Session UUID returned by 'note review start'
    #[arg(value_name = "SESSION")]
    session_id: Uuid,
    #[command(flatten)]
    input: InputOptions,
}

#[derive(Args)]
pub(super) struct WriteOptions {
    /// UUID for retrying the same request (generated if omitted)
    #[arg(long, value_name = "UUID")]
    request_id: Option<Uuid>,
    /// Display name (defaults to Agent)
    #[arg(long, value_name = "NAME")]
    author: Option<String>,
}

#[derive(Args)]
pub(super) struct Thread {
    /// Discussion UUID from 'note review list'
    #[arg(long, value_name = "UUID", required_unless_present = "json")]
    thread_id: Option<Uuid>,
    /// Current request_revision from 'note review list'
    #[arg(long, value_name = "N", required_unless_present = "json")]
    request_revision: Option<u64>,
}

#[derive(Subcommand)]
pub(super) enum Review {
    /// Start or reuse a review and include unresolved comments on the open file
    Start {
        /// Path to the open file
        #[arg(value_hint = clap::ValueHint::FilePath)]
        path: PathBuf,
        #[command(flatten)]
        input: InputOptions,
        #[command(flatten)]
        write: WriteOptions,
    },
    /// Show open and total discussion counts and completion status
    Status(Session),
    /// Read the live Markdown buffer, document_revision and save state
    Read(Session),
    /// List discussions, quotes, replies and request revisions
    List {
        #[command(flatten)]
        session: Session,
        /// Only include discussions that need an agent response
        #[arg(long)]
        pending: bool,
    },
    /// Start a discussion on an exact quote in the current buffer
    #[command(
        after_help = r#"Supply --document-revision, --quote and --body as flags or via --json.
Example:
  note review add "$SESSION" --document-revision "$REV" --quote 'Draft' --body 'Ready?'"#
    )]
    Add {
        #[command(flatten)]
        session: Session,
        /// Current document_revision from 'note review read'
        #[arg(long, value_name = "REV", required_unless_present = "json")]
        document_revision: Option<String>,
        /// Exact text to comment on
        #[arg(long, value_name = "TEXT", required_unless_present = "json")]
        quote: Option<String>,
        /// Text immediately before the quote to distinguish repeated matches
        #[arg(long, value_name = "TEXT")]
        prefix: Option<String>,
        /// Text immediately after the quote
        #[arg(long, value_name = "TEXT")]
        suffix: Option<String>,
        /// Comment text
        #[arg(long, value_name = "TEXT", required_unless_present = "json")]
        body: Option<String>,
        #[command(flatten)]
        write: WriteOptions,
    },
    /// Apply ordered text replacements to the live buffer without saving
    #[command(
        after_help = r#"Supply --thread-id, --request-revision, --document-revision and --edits as flags or via --json.
Example:
  note review edit "$SESSION" --thread-id "$THREAD" --request-revision 1 \
    --document-revision "$REV" --edits '[{"old_text": "Draft","new_text": "Final"}]'"#
    )]
    Edit {
        #[command(flatten)]
        session: Session,
        #[command(flatten)]
        thread: Thread,
        /// Current document_revision from 'note review read'
        #[arg(long, value_name = "REV", required_unless_present = "json")]
        document_revision: Option<String>,
        /// Non-empty JSON array of old_text and new_text replacements
        #[arg(long, value_name = "JSON", required_unless_present = "json", value_parser = parse_array::<ReviewEdit>)]
        edits: Option<JsonArray<ReviewEdit>>,
        #[command(flatten)]
        write: WriteOptions,
    },
    /// Reply to a discussion and optionally link edits for human review
    #[command(
        after_help = r#"Supply --thread-id, --request-revision and --body as flags or via --json.
Example:
  note review reply "$SESSION" --thread-id "$THREAD" --request-revision 1 --body 'Done.'"#
    )]
    Reply {
        #[command(flatten)]
        session: Session,
        #[command(flatten)]
        thread: Thread,
        /// Reply text
        #[arg(long, value_name = "TEXT", required_unless_present = "json")]
        body: Option<String>,
        /// JSON array of change UUIDs returned by 'note review edit'
        #[arg(long, value_name = "JSON", value_parser = parse_array::<Uuid>)]
        change_ids: Option<JsonArray<Uuid>>,
        #[command(flatten)]
        write: WriteOptions,
    },
    /// List edits and their change IDs in chronological order
    Changes(Session),
}

// A single flag holds a JSON array. A bare Vec<T> tells clap to collect repeated flags.
type JsonArray<T> = Vec<T>;

fn parse_array<T: DeserializeOwned>(s: &str) -> serde_json::Result<JsonArray<T>> {
    serde_json::from_str(s)
}

// Consume only the fields understood by the selected operation. Routing always
// comes from positional arguments, even when reading a request from stdin.
struct Input(Map<String, Value>);

impl Input {
    fn read(stdin: impl Read) -> Result<Self> {
        const LIMIT: u64 = 8 << 20;
        let mut bytes = Vec::new();
        stdin.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= LIMIT,
            "review stdin exceeds {LIMIT} bytes"
        );
        Ok(Self(
            serde_json::from_slice(&bytes).context("expected a JSON object on stdin")?,
        ))
    }

    fn optional<T: DeserializeOwned>(&mut self, key: &str, flag: Option<T>) -> Result<Option<T>> {
        let Some(value) = self.0.remove(key) else {
            return Ok(flag);
        };
        ensure!(flag.is_none(), "duplicate field '{key}'");
        serde_json::from_value(value)
            .map(Some)
            .with_context(|| format!("invalid '{key}'"))
    }

    fn required<T: DeserializeOwned>(&mut self, key: &str, flag: Option<T>) -> Result<T> {
        self.optional(key, flag)?
            .with_context(|| format!("missing '{key}'"))
    }
}

impl Review {
    pub(super) fn request(self, stdin: impl Read) -> Result<Value> {
        let options = match &self {
            Self::Start { input, .. } => input,
            Self::Status(session)
            | Self::Read(session)
            | Self::Changes(session)
            | Self::List { session, .. }
            | Self::Add { session, .. }
            | Self::Edit { session, .. }
            | Self::Reply { session, .. } => &session.input,
        };
        let mut input = if options.json {
            Input::read(stdin)?
        } else {
            Input(Map::new())
        };
        let (mut request, write) = match self {
            Self::Start { path, write, .. } => {
                let path = fs::canonicalize(&path)
                    .with_context(|| format!("cannot locate {}", path.display()))?;
                ensure!(path.is_file(), "expected a named Markdown file");
                let path = path.to_str().context("expected a UTF-8 path")?;
                (json!({"op": "start", "path": path}), Some(write))
            }
            Self::Status(session) => (
                json!({"op": "status", "session_id": session.session_id}),
                None,
            ),
            Self::Read(session) => (
                json!({"op": "read", "session_id": session.session_id}),
                None,
            ),
            Self::Changes(session) => (
                json!({"op": "changes", "session_id": session.session_id}),
                None,
            ),
            Self::List { session, pending } => {
                let pending = input
                    .optional("pending", pending.then_some(true))?
                    .unwrap_or_default();
                (
                    json!({"op": "list", "session_id": session.session_id, "pending": pending}),
                    None,
                )
            }
            Self::Add {
                session,
                document_revision,
                quote,
                prefix,
                suffix,
                body,
                write,
            } => {
                let request = json!({
                    "op": "add", "session_id": session.session_id,
                    "document_revision": input.required("document_revision", document_revision)?,
                    "quote": input.required("quote", quote)?,
                    "prefix": input.optional("prefix", prefix)?.unwrap_or_default(),
                    "suffix": input.optional("suffix", suffix)?.unwrap_or_default(),
                    "body": input.required("body", body)?,
                });
                (request, Some(write))
            }
            Self::Edit {
                session,
                thread,
                document_revision,
                edits,
                write,
            } => {
                let edits = input.required("edits", edits)?;
                ensure!(!edits.is_empty(), "expected at least one edit");
                let request = json!({
                    "op": "edit", "session_id": session.session_id,
                    "thread_id": input.required("thread_id", thread.thread_id)?,
                    "request_revision": input.required("request_revision", thread.request_revision)?,
                    "document_revision": input.required("document_revision", document_revision)?,
                    "edits": edits,
                });
                (request, Some(write))
            }
            Self::Reply {
                session,
                thread,
                body,
                change_ids,
                write,
            } => {
                let request = json!({
                    "op": "reply", "session_id": session.session_id,
                    "thread_id": input.required("thread_id", thread.thread_id)?,
                    "request_revision": input.required("request_revision", thread.request_revision)?,
                    "body": input.required("body", body)?,
                    "change_ids": input.optional("change_ids", change_ids)?.unwrap_or_default(),
                });
                (request, Some(write))
            }
        };
        if let Some(write) = write {
            request["request_id"] = json!(
                input
                    .optional("request_id", write.request_id)?
                    .unwrap_or_else(Uuid::new_v4)
            );
            request["author"] = json!(
                input
                    .optional("author", write.author)?
                    .unwrap_or_else(|| "Agent".into())
            );
        }
        if let Some(key) = input.0.keys().next() {
            bail!("unexpected field '{key}'");
        }
        Ok(request)
    }
}
