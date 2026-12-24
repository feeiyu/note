//! One exchange per short review request. User think time is handled by the
//! CLI's resume loop, never by keeping a GUI worker or a channel open.
use super::{Call, Handshake, TIMEOUT, channels, dev, platform, with_timeout};
use anyhow::{Context, Result, bail, ensure};
use async_channel::Sender;
use ipc_channel::ipc::{IpcOneShotServer, IpcReceiver, IpcSender, TryRecvError};
use release_channel::{CHANNEL, Channel};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;
use workspace::review_protocol::{ReviewRequest, ReviewTarget};

// A different prefix prevents older launch-only GUIs from interpreting review
// messages as native paths. Never put the document or session in this address.
pub(super) const PREFIX: &str = "note-review-v1://";
pub(crate) const REQUEST_LIMIT: usize = 8 << 20;
const RESPONSE_LIMIT: usize = 64 << 20;

// The internally tagged business protocol needs JSON, not bincode. String
// also lets ipc-channel transfer UTF-8 payloads without per-byte serialization.
#[derive(Serialize, Deserialize)]
enum Request {
    Locate(String),
    Execute(String),
    Pong,
    Cancel,
}

#[derive(Serialize, Deserialize)]
enum Response {
    Located(Result<bool, String>),
    Finished(String),
    Ping,
}

type Client = Handshake<Request, Response, (String, Uuid)>;

fn connect(slot: u32) -> Result<Client> {
    rendezvous(|url| platform::send(slot, url))
}

fn rendezvous(send: impl FnOnce(&str) -> Result<()>) -> Result<Client> {
    let nonce = Uuid::new_v4();
    let (server, name) = IpcOneShotServer::<Client>::new()?;
    send(&format!("{PREFIX}{nonce}/{name}")).with_context(|| {
        format!(
            "cannot reach Note {} — open the document in that channel first",
            CHANNEL.name()
        )
    })?;
    let (_, client) = server.accept()?;
    ensure!(
        client.tag.0 == CHANNEL.name() && client.tag.1 == nonce,
        "invalid Note review handshake"
    );
    Ok(client)
}

fn select(target: ReviewTarget) -> Result<Client> {
    if CHANNEL != Channel::Dev {
        return connect(0);
    }
    let slots = dev::active()?;
    let owner = match slots.as_slice() {
        [] => bail!("no running Note Dev window; open the document in Note Dev first"),
        [slot] => connect(*slot)?,
        _ => {
            let target = serde_json::to_string(&target)?;
            let mut owner = None;
            for &slot in &slots {
                let client = connect(slot)?;
                client.requests.send(Request::Locate(target.clone()))?;
                let Response::Located(found) = client.responses.recv()? else {
                    bail!("invalid Note owner response");
                };
                if found.map_err(anyhow::Error::msg)? {
                    ensure!(owner.is_none(), "ambiguous_owner");
                    owner = Some(client);
                }
            }
            owner.context("document_not_open")?
        }
    };
    ensure!(
        dev::active()? == slots,
        "Note Dev windows changed; retry the command"
    );
    Ok(owner)
}

pub fn request(request: &ReviewRequest) -> Result<Value> {
    exchange(request, select)
}

fn exchange(
    request: &ReviewRequest,
    select: impl FnOnce(ReviewTarget) -> Result<Client> + Send + 'static,
) -> Result<Value> {
    let body = serde_json::to_string(request)?;
    ensure!(
        body.len() <= REQUEST_LIMIT,
        "review message exceeds {REQUEST_LIMIT} bytes"
    );
    let target = request.target();
    let sent = Arc::new(AtomicBool::new(false));
    let started = sent.clone();
    let deadline = Instant::now() + TIMEOUT;
    let result = with_timeout(move || {
        let client = select(target)?;
        ensure!(Instant::now() < deadline, "Note review timed out");
        started.store(true, Ordering::Release);
        client.requests.send(Request::Execute(body))?;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match client.responses.try_recv_timeout(remaining) {
                Ok(Response::Ping) => {
                    // Finished may already be queued with the request end closed.
                    let _ = client.requests.send(Request::Pong);
                }
                Ok(Response::Finished(body)) => {
                    ensure!(body.len() <= RESPONSE_LIMIT, "review response too large");
                    let result: Value = serde_json::from_str(&body)?;
                    ensure!(result["success"].is_boolean(), "invalid review response");
                    return Ok(result);
                }
                Ok(Response::Located(_)) => bail!("unexpected owner response"),
                Err(TryRecvError::Empty) => {
                    let _ = client.requests.send(Request::Cancel);
                    bail!("Note review timed out");
                }
                Err(error) => return Err(error.into()),
            }
        }
    });
    match result {
        Err(error) if sent.load(Ordering::Acquire) => Ok(json!({
            "success": false, "outcome":"unknown", "error":format!("{error:#}; check review status before retrying")
        })),
        other => other,
    }
}

pub(super) fn serve(address: &str, tx: &Sender<Call>) -> Result<()> {
    let (nonce, name) = address.split_once('/').context("invalid review address")?;
    let nonce = Uuid::parse_str(nonce)?;
    // Keep the instance listener available for launches and concurrent CLIs.
    static ACTIVE: AtomicUsize = AtomicUsize::new(0);
    struct Worker;
    impl Drop for Worker {
        fn drop(&mut self) {
            ACTIVE.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let active = ACTIVE.fetch_add(1, Ordering::Relaxed);
    let worker = Worker;
    ensure!(active < 32, "too many review connections");
    let name = name.to_owned();
    let tx = tx.clone();
    thread::Builder::new()
        .name("note-review".into())
        .spawn(move || {
            let _worker = worker;
            let result = channels(&name, (CHANNEL.name().to_owned(), nonce))
                .and_then(|(rx, reply)| handle(rx, reply, tx));
            if let Err(error) = result {
                log::debug!("Note review connection ended: {error:#}");
            }
        })?;
    Ok(())
}

fn handle(rx: IpcReceiver<Request>, reply: IpcSender<Response>, tx: Sender<Call>) -> Result<()> {
    let deadline = Instant::now() + TIMEOUT;
    let remaining = || deadline.saturating_duration_since(Instant::now());
    let mut message = rx.try_recv_timeout(remaining())?;
    let mut expected = None;
    let mut located = None;
    if let Request::Locate(body) = message {
        ensure!(
            CHANNEL == Channel::Dev && body.len() <= REQUEST_LIMIT,
            "unexpected lookup"
        );
        let target: ReviewTarget = serde_json::from_str(&body)?;
        located = Some(target.clone());
        let (sender, result) = mpsc::sync_channel(1);
        tx.try_send(Call::Locate(target, sender))
            .map_err(|_| anyhow::anyhow!("Note unavailable"))?;
        let owner = result.recv_timeout(remaining())?;
        reply.send(Response::Located(
            owner
                .as_ref()
                .map(Option::is_some)
                .map_err(|e| e.to_string()),
        ))?;
        let Ok(Some(owner)) = owner else {
            return Ok(());
        };
        expected = Some(owner);
        message = rx.try_recv_timeout(remaining())?;
    }
    let Request::Execute(body) = message else {
        bail!("expected review request")
    };
    ensure!(body.len() <= REQUEST_LIMIT, "review request too large");
    let request: Box<ReviewRequest> = serde_json::from_str(&body)?;
    ensure!(
        located.is_none_or(|target| target == request.target()),
        "review target changed"
    );
    ensure!(Instant::now() < deadline, "review timeout");
    let cancelled = Arc::new(AtomicBool::new(false));
    let (sender, result) = mpsc::sync_channel(1);
    tx.try_send(Call::Review {
        request,
        expected,
        cancelled: cancelled.clone(),
        reply: sender,
    })
    .map_err(|_| anyhow::anyhow!("Note unavailable"))?;
    let value = wait(&rx, &reply, result, deadline)
        .inspect_err(|_| cancelled.store(true, Ordering::Release))?;
    let mut body = serde_json::to_string(&value)?;
    if body.len() > RESPONSE_LIMIT {
        body = json!({"success":false,"error":"review response too large","outcome":"unknown"})
            .to_string();
    }
    reply.send(Response::Finished(body))?;
    Ok(())
}

fn wait(
    rx: &IpcReceiver<Request>,
    reply: &IpcSender<Response>,
    result: mpsc::Receiver<Value>,
    deadline: Instant,
) -> Result<Value> {
    let mut ping = Instant::now() + Duration::from_secs(1);
    loop {
        ensure!(Instant::now() < deadline, "review timeout");
        match result.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => return Ok(value),
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("Note window closed"),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        match rx.try_recv() {
            Ok(Request::Pong) | Err(TryRecvError::Empty) => {}
            Ok(Request::Cancel) => bail!("review cancelled"),
            Ok(_) => bail!("unexpected review request"),
            Err(error) => return Err(error.into()),
        }
        if Instant::now() >= ping {
            reply.send(Response::Ping)?;
            ping = Instant::now() + Duration::from_secs(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_uses_instance_handshake_and_reports_a_lost_reply() -> Result<()> {
        let session_id = Uuid::new_v4();
        let request = ReviewRequest::Read { session_id };
        for disconnect in [false, true] {
            let (tx, calls) = async_channel::bounded(1);
            let gui = thread::spawn(move || {
                let Call::Review { request, reply, .. } = calls.recv_blocking().unwrap() else {
                    panic!("expected a review call, not a launch")
                };
                assert!(
                    matches!(*request, ReviewRequest::Read { session_id: id } if id == session_id)
                );
                if !disconnect {
                    reply
                        .send(json!({"success":true,"text":"文".repeat(100_000)}))
                        .unwrap();
                }
            });
            let result = exchange(&request, move |_| {
                rendezvous(|url| super::super::handle(url.as_bytes(), &tx))
            })?;
            gui.join().unwrap();
            assert_eq!(result["success"], !disconnect);
            if disconnect {
                assert_eq!(result["outcome"], "unknown");
            } else {
                assert_eq!(result["text"], "文".repeat(100_000));
            }
        }
        Ok(())
    }

    #[test]
    fn rejects_wrong_channel_or_nonce_before_sending_review_data() {
        for wrong_channel in [true, false] {
            let result = rendezvous(|url| {
                let (nonce, name) = url.strip_prefix(PREFIX).unwrap().split_once('/').unwrap();
                let tag = if wrong_channel {
                    ("other".to_owned(), Uuid::parse_str(nonce)?)
                } else {
                    (CHANNEL.name().to_owned(), Uuid::nil())
                };
                let name = name.to_owned();
                thread::spawn(move || {
                    let _ = channels::<Request, Response, _>(&name, tag);
                });
                Ok(())
            });
            assert!(
                result
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("invalid Note review handshake")
            );
        }
    }

    #[test]
    fn cancel_and_disconnect_invalidate_queued_requests() -> Result<()> {
        for cancel in [true, false] {
            let (tx, calls) = async_channel::bounded(1);
            let (send, rx) = ipc_channel::ipc::channel()?;
            let (reply, _responses) = ipc_channel::ipc::channel()?;
            let worker = thread::spawn(move || handle(rx, reply, tx));
            send.send(Request::Execute(serde_json::to_string(
                &ReviewRequest::Resume {
                    session_id: Uuid::new_v4(),
                },
            )?))?;
            let Call::Review {
                cancelled,
                reply: _pending,
                ..
            } = calls.recv_blocking()?
            else {
                panic!()
            };
            if cancel {
                send.send(Request::Cancel)?;
            }
            drop(send);
            assert!(worker.join().unwrap().is_err());
            assert!(cancelled.load(Ordering::Acquire));
        }
        Ok(())
    }
}
