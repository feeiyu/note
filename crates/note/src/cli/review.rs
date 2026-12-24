use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::{fs, io::Read, path::PathBuf};
use uuid::Uuid;
use workspace::review_protocol::{
    AddRequest, EditRequest, ReplyRequest, ReviewReplacement, ReviewReply, ReviewRequest,
};

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EditInput {
    thread_id: Option<Uuid>,
    request_revision: Option<u64>,
    old_text: String,
    new_text: String,
}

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
    /// Submitted round UUID returned by start or resume
    #[arg(long = "round", alias = "round-id", required_unless_present = "json")]
    round_id: Option<Uuid>,
    /// Discussion UUID from 'note review list'
    #[arg(long, value_name = "UUID", required_unless_present = "json")]
    thread_id: Option<Uuid>,
    /// Current request_revision from 'note review list'
    #[arg(long, value_name = "N", required_unless_present = "json")]
    request_revision: Option<u64>,
}

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true, arg_required_else_help = true)]
pub(super) struct Review {
    /// Open Markdown file to review (equivalent to 'start PATH')
    #[arg(value_hint=clap::ValueHint::FilePath)]
    path: Option<PathBuf>,
    /// Return the session immediately without waiting for submission
    #[arg(long, requires = "path")]
    no_wait: bool,
    #[command(subcommand)]
    action: Option<Action>,
}

impl Review {
    pub(super) fn waits(&self) -> bool {
        match &self.action {
            None => !self.no_wait,
            Some(Action::Start { no_wait, .. } | Action::Resume { no_wait, .. }) => !*no_wait,
            Some(Action::FinishRound { wait, .. }) => *wait,
            _ => false,
        }
    }
    pub(super) fn request(self, stdin: impl Read) -> Result<ReviewRequest> {
        let action = if let Some(action) = self.action {
            action
        } else {
            Action::Start {
                path: self.path.context("missing PATH")?,
                no_wait: self.no_wait,
                input: InputOptions { json: false },
                write: WriteOptions {
                    request_id: None,
                    author: None,
                },
            }
        };
        action.request(stdin)
    }
}

#[derive(Subcommand)]
enum Action {
    /// Start or reuse a review and include unresolved comments on the open file
    Start {
        /// Return the session immediately without waiting for submission
        #[arg(long)]
        no_wait: bool,
        /// Path to the open file
        #[arg(value_hint = clap::ValueHint::FilePath)]
        path: PathBuf,
        #[command(flatten)]
        input: InputOptions,
        #[command(flatten)]
        write: WriteOptions,
    },
    /// Wait for a submission or resume processing an unfinished round
    Resume {
        #[command(flatten)]
        session: Session,
        /// Return immediately, including when still waiting
        #[arg(long)]
        no_wait: bool,
    },
    /// Publish a single history version after answering the submitted requests
    FinishRound {
        #[command(flatten)]
        session: Session,
        /// Submitted round UUID returned by start or resume
        #[arg(long = "round", alias = "round-id", required_unless_present = "json")]
        round_id: Option<Uuid>,
        /// Wait for the next submission or the end of the review
        #[arg(long)]
        wait: bool,
    },
    /// Show open and total discussion counts and completion status
    Status(Session),
    /// Read the live Markdown buffer, document_revision and save state
    Read(Session),
    /// List discussions, quotes, replies and request revisions
    List {
        #[command(flatten)]
        session: Session,
        /// Only unanswered requests from the submitted round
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
        after_help = r#"Supply --round, --thread-id, --request-revision, --document-revision and --edits as flags or via --json.
Example:
  note review edit "$SESSION" --round "$ROUND" --thread-id "$THREAD" --request-revision 1 \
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
        #[arg(long, value_name = "JSON", required_unless_present = "json", value_parser = parse_array::<EditInput>)]
        edits: Option<JsonArray<EditInput>>,
        #[command(flatten)]
        write: WriteOptions,
    },
    /// Reply to a discussion and optionally link edits for human review
    #[command(
        after_help = r#"Supply --round, --thread-id, --request-revision and --body as flags or via --json.
Example:
  note review reply "$SESSION" --round "$ROUND" --thread-id "$THREAD" --request-revision 1 --body 'Done.'"#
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
        const LIMIT: u64 = crate::instance::REQUEST_LIMIT as u64;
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

    fn writer(&mut self, write: WriteOptions) -> Result<(Uuid, String)> {
        let id = self
            .optional("request_id", write.request_id)?
            .unwrap_or_else(Uuid::new_v4);
        let author = self
            .optional("author", write.author)?
            .unwrap_or_else(|| "Agent".into());
        Ok((id, author))
    }

    fn required<T: DeserializeOwned>(&mut self, key: &str, flag: Option<T>) -> Result<T> {
        self.optional(key, flag)?
            .with_context(|| format!("missing '{key}'"))
    }
}

impl Action {
    fn request(self, stdin: impl Read) -> Result<ReviewRequest> {
        let options = match &self {
            Self::Start { input, .. } => input,
            Self::Status(session)
            | Self::Resume { session, .. }
            | Self::FinishRound { session, .. }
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
        let request = match self {
            Self::Start { path, write, .. } => {
                let path = fs::canonicalize(&path).with_context(|| {
                    let commands = Action::augment_subcommands(clap::Command::new("review"));
                    let names = commands
                        .get_subcommands()
                        .map(|cmd| cmd.get_name())
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(
                        "cannot locate {}. Expected a file path or one of {names}",
                        path.display()
                    )
                })?;
                ensure!(path.is_file(), "expected a named Markdown file");
                path.to_str().context("expected a UTF-8 path")?;
                let (request_id, _) = input.writer(write)?;
                ReviewRequest::Start { path, request_id }
            }
            Self::Resume { session, .. } => ReviewRequest::Resume {
                session_id: session.session_id,
            },
            Self::FinishRound {
                session, round_id, ..
            } => ReviewRequest::FinishRound {
                session_id: session.session_id,
                round_id: input.required("round_id", round_id)?,
            },
            Self::Status(session) => ReviewRequest::Status {
                session_id: session.session_id,
            },
            Self::Read(session) => ReviewRequest::Read {
                session_id: session.session_id,
            },
            Self::Changes(session) => ReviewRequest::Changes {
                session_id: session.session_id,
            },
            Self::List { session, pending } => ReviewRequest::List {
                session_id: session.session_id,
                pending: input
                    .optional("pending", pending.then_some(true))?
                    .unwrap_or_default(),
            },
            Self::Add {
                session,
                document_revision,
                quote,
                prefix,
                suffix,
                body,
                write,
            } => {
                let (request_id, author) = input.writer(write)?;
                ReviewRequest::Add(AddRequest {
                    session_id: session.session_id,
                    request_id,
                    author,
                    document_revision: input.required("document_revision", document_revision)?,
                    quote: input.required("quote", quote)?,
                    prefix: input.optional("prefix", prefix)?.unwrap_or_default(),
                    suffix: input.optional("suffix", suffix)?.unwrap_or_default(),
                    body: input.required("body", body)?,
                })
            }
            Self::Edit {
                session,
                thread,
                document_revision,
                edits,
                write,
            } => {
                let (request_id, author) = input.writer(write)?;
                let edits = input.required("edits", edits)?;
                ensure!(!edits.is_empty(), "expected at least one edit");
                let thread_id = input.optional("thread_id", thread.thread_id)?;
                let revision = input.optional("request_revision", thread.request_revision)?;
                let edits = edits
                    .into_iter()
                    .map(|e| {
                        Ok(ReviewReplacement {
                            thread_id: e
                                .thread_id
                                .or(thread_id)
                                .context("each edit requires thread_id")?,
                            request_revision: e
                                .request_revision
                                .or(revision)
                                .context("each edit requires request_revision")?,
                            old_text: e.old_text,
                            new_text: e.new_text,
                        })
                    })
                    .collect::<Result<_>>()?;
                ReviewRequest::Edit(EditRequest {
                    session_id: session.session_id,
                    request_id,
                    author,
                    round_id: input.required("round_id", thread.round_id)?,
                    document_revision: input.required("document_revision", document_revision)?,
                    edits,
                })
            }
            Self::Reply {
                session,
                thread,
                body,
                change_ids,
                write,
            } => {
                let (request_id, author) = input.writer(write)?;
                let replies =
                    if let Some(replies) = input.optional::<Vec<ReviewReply>>("replies", None)? {
                        ensure!(!replies.is_empty(), "expected at least one reply");
                        ensure!(
                            thread.thread_id.is_none()
                                && thread.request_revision.is_none()
                                && body.is_none()
                                && change_ids.is_none(),
                            "cannot mix replies and single reply options"
                        );
                        replies
                    } else {
                        vec![ReviewReply {
                            thread_id: input.required("thread_id", thread.thread_id)?,
                            request_revision: input
                                .required("request_revision", thread.request_revision)?,
                            body: input.required("body", body)?,
                            change_ids: input
                                .optional("change_ids", change_ids)?
                                .unwrap_or_default(),
                        }]
                    };
                ReviewRequest::Reply(ReplyRequest {
                    session_id: session.session_id,
                    request_id,
                    author,
                    round_id: input.required("round_id", thread.round_id)?,
                    replies,
                })
            }
        };
        if let Some(key) = input.0.keys().next() {
            bail!("unexpected field '{key}'");
        }
        Ok(request)
    }
}
