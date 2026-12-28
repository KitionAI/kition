// Copied from kition-sdk crates/kition-kits/src/bridge.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The Kit AI bridge (Kition platform KitAgent A7 to A10): when a file is open in a kit editor in the
//! renderer, the agent's kit tools act on that live editor instead of a headless copy, so the
//! person sees the edit at once and it joins the editor's undo history.
//!
//! The renderer holds one stream per window, `GET /v1/kits/bridge` (server-sent events). Each
//! event is one JSON-RPC 2.0 message from the runtime (the harness) to the renderer (the host):
//! `kit/documents`, `kit/call`, and `kit/preview` requests. The renderer answers with
//! `POST /v1/kits/bridge?session=<id>`, one JSON-RPC message per request, and sends `kit.changed`
//! notifications the same way. A stream that closes takes its pending requests with it; the
//! agent then falls back to the headless kit. A window that is only silent (its editor is busy)
//! still has the documents it listed last: the agent waits for it and never edits the file under it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

/// A bridge session id's bits: the integers a JavaScript number holds exactly (2^53 - 1).
const SESSION_ID_MASK: u64 = (1 << 53) - 1;
/// How long the renderer has to list its open documents.
const DOCUMENTS_TIMEOUT: Duration = Duration::from_secs(3);
/// The failure of a request whose window went away, and the `data.reason` of one not answered in time.
const WINDOW_CLOSED: &str = "the editor window closed";
const TIMEOUT: &str = "timeout";
/// How long one tool call on a live document may take (a long series of edits).
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// A document open in a renderer kit editor, as `kit/documents` reports it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDocument {
    /// Workspace-relative, `/`-separated.
    pub path: String,
    /// The kit's id, for example `kit.vector`.
    pub kit: String,
    pub dirty: bool,
    pub revision: u64,
    /// The bridge session (renderer window) that has it open.
    #[serde(default)]
    pub session: u64,
    /// What the editor does for the agent beyond the Kit AI bridge's first requests, as the kit
    /// listed it to its host (Kit UI protocol capabilities): `context`, its `ai/run` steps take
    /// a call context and run in an editor state of the agent's own; `changes`, it answers the
    /// `kit/call` tools `version` and `changes {since}` from its KDM state (C3b).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    /// Whether the person sees it as open in the window: `false` for a file the window opened for the agent
    /// alone, which it closes once the agent no longer uses it.
    #[serde(default = "shown")]
    pub shown: bool,
    /// The person closed it in this window and has not opened it since; the window then has it open for the
    /// agent alone.
    #[serde(default)]
    pub closed_by_person: bool,
}

/// A window that says nothing of it shows every document it has open.
fn shown() -> bool {
    true
}

impl LiveDocument {
    /// Whether the editor listed `capability`.
    pub fn can(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|listed| listed == capability)
    }
}

/// A bridge request the editor refused: its message, and the error's `data` when it sent one (an
/// object-model refusal's `{ code, index, message }`, a refusal's `{ reason }`), so the agent's
/// tools can answer a structured error code.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BridgeFailure {
    pub message: String,
    pub data: Option<Value>,
}

impl BridgeFailure {
    fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), data: None }
    }

    /// This failure of a request that edits a document, sent to its window: one the window never
    /// answered may have been carried out, which `data.unanswered` says.
    fn of_edit(mut self) -> Self {
        let timeout = self.data.as_ref().is_some_and(|data| data["reason"] == TIMEOUT);
        if timeout || self.message == WINDOW_CLOSED {
            self.message.push_str(": it may have made the edits, or make them yet. Inspect the document before you make them again");
            self.data.get_or_insert_with(|| json!({}))["unanswered"] = Value::Bool(true);
        }
        self
    }
}

impl From<&str> for BridgeFailure {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

impl std::fmt::Display for BridgeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

type Pending = oneshot::Sender<Result<Value, BridgeFailure>>;

struct Session {
    tx: mpsc::UnboundedSender<Value>,
    pending: Mutex<HashMap<u64, Pending>>,
    /// The documents it listed last.
    listed: Mutex<Vec<LiveDocument>>,
}

/// A live document's edit, as `kit.changed` reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveChange {
    /// Workspace-relative, `/`-separated.
    pub path: String,
    pub revision: u64,
    /// `person` or `agent`.
    pub by: String,
}

/// The runtime's end of the bridge: the connected renderer windows and their pending requests.
pub struct Bridge {
    sessions: Mutex<HashMap<u64, Arc<Session>>>,
    next_request: AtomicU64,
    /// The last revision each live document reported through `kit.changed`, by path.
    revisions: Mutex<HashMap<String, (u64, String)>>,
    /// Every `kit.changed`, for whoever follows live edits (the host table client's triggers).
    changes: tokio::sync::broadcast::Sender<LiveChange>,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            sessions: Mutex::default(),
            next_request: AtomicU64::default(),
            revisions: Mutex::default(),
            changes: tokio::sync::broadcast::channel(256).0,
        }
    }
}

/// Paths as both sides name them: workspace-relative, no leading `./` or `/`.
pub fn normalize(path: &str) -> String {
    path.trim().trim_start_matches("./").trim_start_matches('/').to_owned()
}

impl Bridge {
    /// A new renderer stream: its session id, and the messages to send it. The id is drawn at
    /// random (53 bits, so a JavaScript number holds it exactly), never counted: who answers for
    /// a session must have been told its id on the stream, not guess it.
    pub fn connect(self: &Arc<Self>) -> (u64, mpsc::UnboundedReceiver<Value>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let id = loop {
            let id = rand::random::<u64>() & SESSION_ID_MASK;
            if id != 0 && !sessions.contains_key(&id) {
                break id;
            }
        };
        let _ = tx.send(json!({ "jsonrpc": "2.0", "method": "bridge.ready", "params": { "session": id } }));
        sessions.insert(id, Arc::new(Session { tx, pending: Mutex::default(), listed: Mutex::default() }));
        (id, rx)
    }

    /// The renderer's stream closed: its pending requests fail at once.
    pub fn disconnect(&self, session: u64) {
        let removed = self.sessions.lock().unwrap_or_else(PoisonError::into_inner).remove(&session);
        if let Some(session) = removed {
            for (_, waiting) in session.pending.lock().unwrap_or_else(PoisonError::into_inner).drain() {
                let _ = waiting.send(Err(BridgeFailure::new(WINDOW_CLOSED)));
            }
        }
    }

    /// Hears every live document's `kit.changed` from now on.
    pub fn subscribe_changes(&self) -> tokio::sync::broadcast::Receiver<LiveChange> {
        self.changes.subscribe()
    }

    pub fn connected(&self) -> bool {
        !self.sessions.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }

    /// Sends `method` with `params` as a notification (no reply expected) to every connected
    /// renderer window, such as `table/changed`. A window whose stream has gone away silently
    /// drops the message; it reconnects and resyncs on its own.
    pub fn broadcast(&self, method: &str, params: Value) {
        let sessions: Vec<Arc<Session>> = self.sessions.lock().unwrap_or_else(PoisonError::into_inner).values().cloned().collect();
        for session in sessions {
            let _ = session.tx.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
        }
    }

    fn session(&self, id: u64) -> Option<Arc<Session>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner).get(&id).cloned()
    }

    /// A message the renderer posted: an answer to a request, or a `kit.changed` notification.
    pub fn receive(&self, session: u64, message: &Value) -> Result<(), String> {
        let Some(open) = self.session(session) else {
            return Err(format!("no bridge session {session}"));
        };
        if message.get("method").and_then(Value::as_str) == Some("kit.changed") {
            let params = &message["params"];
            let path = normalize(params["path"].as_str().unwrap_or_default());
            let by = params["by"].as_str().unwrap_or("person").to_owned();
            let revision = params["revision"].as_u64().unwrap_or_default();
            tracing::debug!(%path, revision, %by, "kit document changed");
            self.revisions.lock().unwrap_or_else(PoisonError::into_inner).insert(path.clone(), (revision, by.clone()));
            let _ = self.changes.send(LiveChange { path, revision, by });
            return Ok(());
        }
        let id = message.get("id").and_then(Value::as_u64).ok_or("a bridge answer needs a numeric id")?;
        let waiting = open.pending.lock().unwrap_or_else(PoisonError::into_inner).remove(&id).ok_or_else(|| format!("no pending request {id}"))?;
        let outcome = match message.get("error") {
            Some(error) => Err(BridgeFailure {
                message: error.get("message").and_then(Value::as_str).unwrap_or("the editor failed").to_owned(),
                data: error.get("data").filter(|data| !data.is_null()).cloned(),
            }),
            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
        };
        let _ = waiting.send(outcome);
        Ok(())
    }

    pub(crate) async fn request(&self, session: u64, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.request_detailed(session, method, params, timeout).await.map_err(|failure| failure.message)
    }

    async fn request_detailed(&self, session: u64, method: &str, params: Value, timeout: Duration) -> Result<Value, BridgeFailure> {
        let open = self.session(session).ok_or_else(|| BridgeFailure::new(WINDOW_CLOSED))?;
        let id = self.next_request.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        open.pending.lock().unwrap_or_else(PoisonError::into_inner).insert(id, tx);
        if open.tx.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).is_err() {
            self.disconnect(session);
            return Err(BridgeFailure::new(WINDOW_CLOSED));
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => Err(BridgeFailure::new(WINDOW_CLOSED)),
            Err(_) => {
                open.pending.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
                Err(BridgeFailure { message: format!("the editor did not answer `{method}` in time"), data: Some(json!({ "reason": TIMEOUT })) })
            }
        }
    }

    /// The documents open in every connected renderer window: a window that does not answer in
    /// time has those it listed last.
    pub async fn documents(&self) -> Vec<LiveDocument> {
        self.documents_within(DOCUMENTS_TIMEOUT).await
    }

    async fn documents_within(&self, timeout: Duration) -> Vec<LiveDocument> {
        let sessions: Vec<(u64, Arc<Session>)> =
            self.sessions.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(id, session)| (*id, Arc::clone(session))).collect();
        let mut all = Vec::new();
        for (session, open) in sessions {
            match self.request_detailed(session, "kit/documents", json!({}), timeout).await {
                Ok(answer) => {
                    let documents: Vec<LiveDocument> =
                        serde_json::from_value(answer.get("documents").cloned().unwrap_or(Value::Null)).unwrap_or_default();
                    let documents = documents.into_iter().map(|document| LiveDocument { session, path: normalize(&document.path), ..document });
                    let documents: Vec<LiveDocument> = documents.collect();
                    open.listed.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&documents);
                    all.extend(documents);
                }
                // Closed meanwhile: it has nothing open.
                Err(_) if self.session(session).is_none() => {}
                Err(_) => all.extend(open.listed.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned()),
            }
        }
        all
    }

    /// The live editor that has `path` open, if any.
    pub async fn find(&self, path: &str) -> Option<LiveDocument> {
        if !self.connected() {
            return None;
        }
        let path = normalize(path);
        self.documents().await.into_iter().find(|document| document.path == path)
    }

    /// Runs one of the kit's document tools (`inspect`, `commands`, `run`, `describe`, `batch`,
    /// `draft_ready`, `draft_reopen`) on the live document; answers the tool's canonical output.
    pub async fn call(&self, document: &LiveDocument, tool: &str, arguments: Value) -> Result<Value, BridgeFailure> {
        self.call_within(document, tool, arguments, CALL_TIMEOUT).await
    }

    async fn call_within(&self, document: &LiveDocument, tool: &str, arguments: Value, timeout: Duration) -> Result<Value, BridgeFailure> {
        let params = json!({ "path": document.path, "kit": document.kit, "tool": tool, "arguments": arguments });
        let sent = self.session(document.session).is_some();
        let answer = self.request_detailed(document.session, "kit/call", params, timeout).await;
        answer.map_err(|failure| if sent && matches!(tool, "run" | "batch") { failure.of_edit() } else { failure })
    }

    /// A PNG preview of the live document, at most `max_size` pixels on its longer side.
    pub async fn preview(&self, document: &LiveDocument, max_size: u32) -> Result<Vec<u8>, String> {
        self.preview_of(document, max_size, false).await
    }

    /// A PNG preview of the agent's draft of the live document (standard 2.0 A12).
    pub async fn preview_draft(&self, document: &LiveDocument, max_size: u32) -> Result<Vec<u8>, String> {
        self.preview_of(document, max_size, true).await
    }

    async fn preview_of(&self, document: &LiveDocument, max_size: u32, draft: bool) -> Result<Vec<u8>, String> {
        use base64::Engine as _;
        let mut params = json!({ "path": document.path, "maxSize": max_size });
        if draft {
            params["draft"] = Value::Bool(true);
        }
        let answer = self.request(document.session, "kit/preview", params, CALL_TIMEOUT).await?;
        let encoded = answer.get("png").and_then(Value::as_str).ok_or("the preview had no image")?;
        base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|error| error.to_string())
    }

    /// The last change a live document reported: its revision, and who made it (`person` or `agent`).
    pub fn last_change(&self, path: &str) -> Option<(u64, String)> {
        self.revisions.lock().unwrap_or_else(PoisonError::into_inner).get(&normalize(path)).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A renderer window that answers like the real one, on its own task.
    fn renderer(bridge: &Arc<Bridge>, documents: Value) -> u64 {
        let (session, mut rx) = bridge.connect();
        let bridge = bridge.clone();
        tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                let Some(id) = message["id"].as_u64() else {
                    continue;
                };
                let result = match message["method"].as_str() {
                    Some("kit/documents") => json!({ "documents": documents }),
                    Some("kit/call") if message["params"]["tool"] == "fail" => {
                        let _ = bridge.receive(session, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": "refused", "data": { "code": "read-only", "index": 0, "message": "refused" } } }));
                        continue;
                    }
                    Some("kit/call") => json!({ "echo": message["params"] }),
                    Some("kit/preview") => json!({ "png": "iVBORw0K" }),
                    _ => continue,
                };
                let _ = bridge.receive(session, &json!({ "jsonrpc": "2.0", "id": id, "result": result }));
            }
        });
        session
    }

    #[tokio::test]
    async fn calls_reach_the_window_that_has_the_file_open() {
        let bridge = Arc::new(Bridge::default());
        assert!(bridge.find("art/a.kvector").await.is_none(), "no windows: headless");
        renderer(&bridge, json!([]));
        let second = renderer(&bridge, json!([{ "path": "/art/a.kvector", "kit": "kit.vector", "dirty": false, "revision": 3 }]));
        let live = bridge.find("./art/a.kvector").await.unwrap_or_else(|| panic!("found"));
        assert_eq!((live.session, live.revision, live.path.as_str()), (second, 3, "art/a.kvector"));
        let answer = bridge.call(&live, "run", json!({ "steps": [] })).await.unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(answer["echo"]["tool"], "run");
        assert_eq!(answer["echo"]["kit"], "kit.vector");
        assert_eq!(
            bridge.call(&live, "fail", json!({})).await,
            Err(BridgeFailure { message: "refused".into(), data: Some(json!({ "code": "read-only", "index": 0, "message": "refused" })) }),
            "the editor's error data reaches the tools"
        );
        assert_eq!(bridge.preview(&live, 64).await.unwrap_or_default()[..4], [0x89, b'P', b'N', b'G']);
    }

    #[tokio::test]
    async fn a_document_open_for_the_agent_alone_says_so() {
        let bridge = Arc::new(Bridge::default());
        let listed = |path: &str, more: Value| {
            let mut document = json!({ "path": path, "kit": "kit.vector", "dirty": false, "revision": 1 });
            document.as_object_mut().unwrap_or_else(|| panic!("an object")).extend(more.as_object().cloned().unwrap_or_default());
            document
        };
        renderer(
            &bridge,
            json!([
                listed("tab", json!({})),
                listed("unseen", json!({ "shown": false })),
                listed("closed", json!({ "shown": false, "closedByPerson": true }))
            ]),
        );
        let places: Vec<(bool, bool)> = bridge.documents().await.iter().map(|document| (document.shown, document.closed_by_person)).collect();
        assert_eq!(places, [(true, false), (false, false), (false, true)]);
    }

    #[tokio::test]
    async fn a_closed_window_fails_its_calls_at_once() {
        let bridge = Arc::new(Bridge::default());
        let (session, rx) = bridge.connect();
        let live = LiveDocument {
            path: "a.kmotion".into(),
            kit: "kit.motion".into(),
            dirty: false,
            revision: 1,
            session,
            capabilities: Vec::new(),
            shown: true,
            closed_by_person: false,
        };
        let call = {
            let bridge = bridge.clone();
            let live = live.clone();
            tokio::spawn(async move { bridge.call(&live, "inspect", json!({})).await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(rx);
        bridge.disconnect(session);
        let outcome = call.await.unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(outcome, Err("the editor window closed".into()));
        assert!(!bridge.connected());
        assert!(bridge.receive(session, &json!({ "id": 1, "result": {} })).is_err());
    }

    /// regressions/issue-silent-window: a window whose editor was busy for three seconds counted as
    /// having nothing open, so the agent edited the file under the open editor; and edits it did
    /// not answer in time were answered as ones to make again, so they were made twice.
    #[tokio::test]
    async fn a_silent_window_keeps_its_documents_and_its_edits_are_not_retried() {
        use crate::tools::KitToolError;
        let short = Duration::from_millis(40);
        let bridge = Arc::new(Bridge::default());
        let (session, mut rx) = bridge.connect();
        let _ = rx.recv().await;
        let listing = tokio::spawn({
            let bridge = bridge.clone();
            async move { bridge.documents().await }
        });
        let asked = rx.recv().await.unwrap_or_default();
        let open = json!([{ "path": "a.kvector", "kit": "kit.vector", "dirty": true, "revision": 2 }]);
        bridge.receive(session, &json!({ "id": asked["id"], "result": { "documents": open } })).unwrap_or_else(|err| panic!("{err}"));
        let listed = listing.await.unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(listed.len(), 1);
        // From here the window gets every request and answers none.
        assert_eq!(bridge.documents_within(short).await, listed, "still open");
        for tool in ["run", "batch"] {
            let late = bridge.call_within(&listed[0], tool, json!({}), short).await.unwrap_err();
            assert!(late.message.contains("may have made the edits"), "{late}");
            let error = KitToolError::from_bridge(late);
            assert!(!error.retryable && error.to_json()["code"] == "timeout", "{error:?}");
        }
        let read = bridge.call_within(&listed[0], "inspect", json!({}), short).await.unwrap_err();
        assert!(KitToolError::from_bridge(read).retryable, "a read may be made again");
        // A window that closes has nothing open.
        bridge.disconnect(session);
        assert!(bridge.documents_within(short).await.is_empty());
        let gone = bridge.call(&listed[0], "run", json!({})).await;
        assert_eq!(gone, Err("the editor window closed".into()), "nothing was sent");
    }

    /// Bridge session ids were a counter (1, 2, 3, ...), so whoever could post to the bridge could
    /// answer for a window it was never told about (regressions/issue-bridge-session-ids).
    #[tokio::test]
    async fn session_ids_are_drawn_not_counted() {
        let bridge = Arc::new(Bridge::default());
        let ids: Vec<u64> = (0..64).map(|_| bridge.connect().0).collect();
        assert!(ids.iter().all(|id| *id != 0 && *id <= SESSION_ID_MASK), "{ids:?}");
        let distinct: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(distinct.len(), ids.len());
        assert!(!ids.windows(2).all(|pair| pair[1] == pair[0] + 1), "not a counter: {ids:?}");
        assert!(ids.iter().filter(|id| **id < 1 << 32).count() < 4, "drawn from 53 bits: {ids:?}");
    }

    #[tokio::test]
    async fn remembers_who_changed_a_document() {
        let bridge = Arc::new(Bridge::default());
        let (session, _rx) = bridge.connect();
        bridge
            .receive(session, &json!({ "jsonrpc": "2.0", "method": "kit.changed", "params": { "path": "a.klayout", "revision": 7, "by": "agent" } }))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(bridge.last_change("/a.klayout"), Some((7, "agent".to_owned())));
    }

    #[tokio::test]
    async fn broadcast_reaches_every_connected_window_as_a_notification() {
        let bridge = Arc::new(Bridge::default());
        let (first, mut first_rx) = bridge.connect();
        let (second, mut second_rx) = bridge.connect();
        // Drain the `bridge.ready` each session gets on connect.
        let _ = first_rx.recv().await;
        let _ = second_rx.recv().await;

        bridge.broadcast("table/changed", json!({ "documentId": "1" }));

        let expected = json!({
            "jsonrpc": "2.0",
            "method": "table/changed",
            "params": { "documentId": "1" },
        });
        assert_eq!(first_rx.recv().await, Some(expected.clone()));
        assert_eq!(second_rx.recv().await, Some(expected));

        bridge.disconnect(first);
        bridge.disconnect(second);
        // A broadcast with no connected window is a no-op, not an error.
        bridge.broadcast("table/changed", json!({}));
    }
}
