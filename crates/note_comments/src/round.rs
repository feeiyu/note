//! A session spans user submissions. Only the requests captured at submit
//! time may be answered for this round, even after a process restart.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRound {
    pub id: Uuid,
    pub submitted_at: DateTime<Utc>,
    pub requests: Vec<SubmittedRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_version_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmittedRequest {
    pub thread_id: Uuid,
    pub request_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<[u8; 32]>,
}

impl ReviewRound {
    pub fn pending(&self, t: &Thread) -> bool {
        t.status == Status::Open
            && self.requests.iter().any(|q| {
                q.thread_id == t.id
                    && q.request_revision == t.request_revision
                    && q.reply_id.is_none()
            })
    }
}

impl ReviewSession {
    pub fn processing(&self) -> Option<&ReviewRound> {
        self.rounds.last().filter(|r| r.finished_at.is_none())
    }
    pub(super) fn validate_rounds(&self, ids: &mut HashSet<Uuid>) -> io::Result<()> {
        for (i, r) in self.rounds.iter().enumerate() {
            let mut threads = HashSet::new();
            if r.id.is_nil()
                || !ids.insert(r.id)
                || r.after_version_id.is_some_and(|id| id.is_nil())
                || r.requests.is_empty()
                || r.finished_at.is_some() != r.after_version_id.is_some()
                || (r.finished_at.is_none()
                    && (i + 1 != self.rounds.len() || self.completed_at.is_some()))
                || r.requests.iter().any(|q| {
                    q.thread_id.is_nil()
                        || q.reply_id.is_some_and(|id| id.is_nil())
                        || q.request_revision == 0
                        || !threads.insert(q.thread_id)
                })
            {
                return Err(invalid("invalid submission"));
            }
        }
        Ok(())
    }
}

impl Review {
    pub fn processing(&self) -> Option<&ReviewRound> {
        self.active_session()?.processing()
    }

    /// An unresolved discussion can be explicitly resubmitted without
    /// changing the text of the previous request.
    pub fn processing_status(&self, t: &Thread) -> ProcessingStatus {
        let status = t.processing_status();
        if status == ProcessingStatus::AwaitingReview
            && self.processing().is_some_and(|r| r.pending(t))
        {
            ProcessingStatus::Pending
        } else {
            status
        }
    }

    pub fn outstanding(&self, round: &ReviewRound) -> usize {
        let pending: HashSet<_> = round
            .requests
            .iter()
            .filter(|q| q.reply_id.is_none())
            .map(|q| (q.thread_id, q.request_revision))
            .collect();
        self.threads
            .iter()
            .filter(|t| t.status == Status::Open && pending.contains(&(t.id, t.request_revision)))
            .count()
    }

    pub(super) fn submit_round(&mut self, session: Uuid, id: Uuid) -> io::Result<()> {
        if self
            .active_session()
            .is_none_or(|s| s.id != session || s.processing().is_some())
        {
            return Err(invalid("session is not accepting submissions"));
        }
        let requests: Vec<_> = self
            .threads
            .iter()
            .filter(|t| t.session_id == Some(session) && t.status == Status::Open)
            .map(|t| SubmittedRequest {
                thread_id: t.id,
                request_revision: t.request_revision,
                reply_id: None,
                fingerprint: None,
            })
            .collect();
        if requests.is_empty() {
            return Err(invalid("no open discussions"));
        }
        self.version = 3;
        self.sessions.last_mut().unwrap().rounds.push(ReviewRound {
            id,
            submitted_at: Utc::now(),
            requests,
            finished_at: None,
            after_version_id: None,
        });
        Ok(())
    }

    pub(super) fn respond(
        &mut self,
        round: Uuid,
        replies: Vec<(Uuid, Comment)>,
        fingerprint: [u8; 32],
    ) -> io::Result<()> {
        if replies.is_empty() || self.processing().is_none_or(|r| r.id != round) {
            return Err(invalid("round_not_processing"));
        }
        let mut seen = HashSet::new();
        for (thread, reply) in replies {
            let target = self.thread_mut(thread)?;
            if !seen.insert(thread)
                || !reply.is_agent
                || target.status != Status::Open
                || reply.reply_revision != Some(target.request_revision)
            {
                return Err(invalid("request_revision_conflict"));
            }
            let id = reply.id;
            let revision = target.request_revision;
            target.comments.push(reply);
            let request = self
                .sessions
                .last_mut()
                .unwrap()
                .rounds
                .last_mut()
                .unwrap()
                .requests
                .iter_mut()
                .find(|q| q.thread_id == thread && q.request_revision == revision)
                .ok_or_else(|| invalid("request_not_submitted"))?;
            if request.reply_id.is_some() {
                return Err(invalid("already_answered"));
            }
            request.reply_id = Some(id);
            request.fingerprint = Some(fingerprint);
        }
        Ok(())
    }

    pub(super) fn finish_round(&mut self, id: Uuid, version: Uuid) -> io::Result<()> {
        let round = self
            .processing()
            .filter(|r| r.id == id)
            .ok_or_else(|| invalid("round_not_processing"))?;
        if self.outstanding(round) != 0 {
            return Err(invalid("unanswered_requests"));
        }
        let round = self.sessions.last_mut().unwrap().rounds.last_mut().unwrap();
        round.finished_at = Some(Utc::now());
        round.after_version_id = Some(version);
        Ok(())
    }
}
