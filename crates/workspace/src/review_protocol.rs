//! Wire format shared by the CLI, socket listener and workspace.
//! CLI shorthands are expanded before a request crosses the process boundary.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ReviewTarget {
    File { path: PathBuf },
    Session { session_id: Uuid },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ReviewRequest {
    Probe(ReviewTarget),
    Start {
        path: PathBuf,
        request_id: Uuid,
    },
    Resume {
        session_id: Uuid,
    },
    Read {
        session_id: Uuid,
    },
    Status {
        session_id: Uuid,
    },
    Changes {
        session_id: Uuid,
    },
    List {
        session_id: Uuid,
        #[serde(default)]
        pending: bool,
    },
    FinishRound {
        session_id: Uuid,
        round_id: Uuid,
    },
    Add(AddRequest),
    Edit(EditRequest),
    Reply(ReplyRequest),
}

impl ReviewRequest {
    pub fn target(&self) -> ReviewTarget {
        match self {
            Self::Probe(target) => target.clone(),
            Self::Start { path, .. } => ReviewTarget::File { path: path.clone() },
            Self::Read { session_id }
            | Self::Resume { session_id }
            | Self::Status { session_id }
            | Self::List { session_id, .. }
            | Self::Changes { session_id }
            | Self::FinishRound { session_id, .. }
            | Self::Add(AddRequest { session_id, .. })
            | Self::Edit(EditRequest { session_id, .. })
            | Self::Reply(ReplyRequest { session_id, .. }) => ReviewTarget::Session {
                session_id: *session_id,
            },
        }
    }

    pub fn request_id(&self) -> Option<Uuid> {
        match self {
            Self::Start { request_id, .. }
            | Self::Add(AddRequest { request_id, .. })
            | Self::Edit(EditRequest { request_id, .. })
            | Self::Reply(ReplyRequest { request_id, .. }) => Some(*request_id),
            _ => None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddRequest {
    pub session_id: Uuid,
    pub request_id: Uuid,
    pub author: String,
    pub document_revision: String,
    pub quote: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    pub body: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditRequest {
    pub session_id: Uuid,
    pub request_id: Uuid,
    pub author: String,
    pub round_id: Uuid,
    pub document_revision: String,
    pub edits: Vec<ReviewReplacement>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewReplacement {
    pub thread_id: Uuid,
    pub request_revision: u64,
    pub old_text: String,
    pub new_text: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyRequest {
    pub session_id: Uuid,
    pub request_id: Uuid,
    pub author: String,
    pub round_id: Uuid,
    pub replies: Vec<ReviewReply>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewReply {
    pub thread_id: Uuid,
    pub request_revision: u64,
    pub body: String,
    #[serde(default)]
    pub change_ids: Vec<Uuid>,
}
