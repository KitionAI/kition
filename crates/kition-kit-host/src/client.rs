// Copied from kition-sdk crates/kition-kit-host/src/client.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A Kit Process Protocol client connection: request and response correlation,
//! timeouts with `$/cancelRequest`, a notification stream, and, on the host
//! connection, the answers to the kit's own requests (`storage.*`, section 5.1).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use kition_kit_process_protocol::framing::{self, read_frame_async, write_frame_async};
use kition_kit_process_protocol::launch::request_timeout;
use kition_kit_process_protocol::methods::{AnswerPart, CancelRequest, Initialize, Initialized};
use kition_kit_process_protocol::transport::{BoxReader, BoxWriter};
use kition_kit_process_protocol::types::{ANSWER_PARTS_FEATURE, AnswerPartParams, Empty, InitializeParams, InitializeResult};
use kition_kit_process_protocol::{Message, Notification, NotificationMethod, Request, RequestId, RequestMethod, RpcError, answer_parts};
use serde::Deserialize as _;
use serde_json::Value;
use tokio::io::BufReader;
use tokio::sync::{mpsc, oneshot, watch};

use crate::kit_files::HostService;
use crate::process::LaunchError;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The kit could not be started ([`crate::HeadlessKit::launch`]).
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error("kit error: {0}")]
    Rpc(RpcError),
    #[error("`{0}` timed out")]
    Timeout(String),
    #[error("the kit exceeded its process memory ceiling")]
    MemoryLimit,
    #[error("the kit was stopped because its resident size could not be monitored")]
    MemoryMonitor,
    #[error("the kit request was cancelled")]
    Cancelled,
    #[error("the kit closed the connection")]
    Closed,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("could not encode or decode a message: {0}")]
    Json(#[from] serde_json::Error),
}

impl ClientError {
    /// The JSON-RPC error, when the kit answered with one.
    pub fn rpc(&self) -> Option<&RpcError> {
        match self {
            Self::Rpc(error) => Some(error),
            _ => None,
        }
    }

    /// The Kit Process Protocol reason (`error.data.reason`) of a JSON-RPC error, as sent.
    pub fn reason(&self) -> Option<&str> {
        self.data()?.get("reason")?.as_str()
    }

    /// The JSON-RPC error's `data`.
    pub fn data(&self) -> Option<&Value> {
        self.rpc()?.data.as_ref()
    }

    /// Whether the kit itself is gone or unresponsive rather than refusing this one request: the
    /// host should stop using the process.
    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::Launch(_) | Self::Timeout(_) | Self::MemoryLimit | Self::MemoryMonitor | Self::Closed | Self::Io(_))
    }
}

struct Waiting {
    answer: oneshot::Sender<Result<Value, RpcError>>,
    progress: Option<mpsc::Sender<kition_kit_process_protocol::types::ProgressParams>>,
    /// The text so far of an answer that arrives in parts (`answer.parts`).
    parts: String,
    /// The request is `kit.initialize`: its answer says whether later ones may come in parts.
    initializes: bool,
}

impl Waiting {
    /// Ends the request with `outcome`. What the kit granted holds from here on, before the next
    /// message is read.
    fn end(self, shared: &Shared, outcome: Result<Value, RpcError>) {
        if self.initializes
            && let Ok(result) = &outcome
        {
            let granted = result["capabilities"]["features"].as_array().is_some_and(|granted| granted.iter().any(|one| one == ANSWER_PARTS_FEATURE));
            shared.in_parts.store(granted, Ordering::Relaxed);
        }
        let _ = self.answer.send(outcome);
    }
}

type Pending = Mutex<HashMap<RequestId, Waiting>>;
type AbortAction = Arc<dyn Fn() -> tokio::task::JoinHandle<()> + Send + Sync>;
type AbortActions = Arc<Mutex<HashMap<String, AbortAction>>>;

/// The control of one outer host call. A scope follows its sequential kit requests; request
/// ids remain local to each connection and are never exposed as MCP progress tokens.
#[derive(Clone)]
pub struct RequestControl {
    pub cancelled: watch::Receiver<bool>,
    pub progress: Option<mpsc::Sender<kition_kit_process_protocol::types::ProgressParams>>,
    aborts: AbortActions,
    goes_on: Arc<AtomicBool>,
}

tokio::task_local! {
    static CONTROL: RequestControl;
}

impl RequestControl {
    pub fn new(cancelled: watch::Receiver<bool>, progress: Option<mpsc::Sender<kition_kit_process_protocol::types::ProgressParams>>) -> Self {
        Self { cancelled, progress, aborts: Arc::default(), goes_on: Arc::default() }
    }

    /// The running call goes on after a cancellation until it reaches a point it can end at
    /// ([`RequestControl::is_cancelled`]): cutting its request off would stop a kit that holds unsaved
    /// work of earlier calls.
    pub fn go_on() {
        let _ = CONTROL.try_with(|control| control.goes_on.store(true, Ordering::Relaxed));
    }

    /// Whether the call goes on after a cancellation ([`RequestControl::go_on`]).
    pub fn goes_on(&self) -> bool {
        self.goes_on.load(Ordering::Relaxed)
    }

    /// Whether the running call was cancelled.
    pub fn is_cancelled() -> bool {
        CONTROL.try_with(|control| *control.cancelled.borrow()).unwrap_or(false)
    }

    pub fn on_abort(key: String, action: AbortAction) {
        let _ = CONTROL.try_with(|control| control.aborts.lock().unwrap_or_else(PoisonError::into_inner).insert(key, action));
    }

    pub fn abort(&self) -> Vec<tokio::task::JoinHandle<()>> {
        let actions = std::mem::take(&mut *self.aborts.lock().unwrap_or_else(PoisonError::into_inner));
        actions.into_values().map(|action| action()).collect()
    }

    pub async fn scope<F: std::future::Future>(&self, future: F) -> F::Output {
        CONTROL.scope(self.clone(), future).await
    }
}

struct PendingRequest {
    shared: Arc<Shared>,
    id: RequestId,
    complete: bool,
}

impl Drop for PendingRequest {
    fn drop(&mut self) {
        self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.id);
        if !self.complete {
            let shared = Arc::clone(&self.shared);
            let id = self.id.clone();
            tokio::spawn(async move { cancel_on(&shared, id).await });
        }
    }
}

async fn cancel_on(shared: &Shared, id: RequestId) {
    let notification = Notification::new(CancelRequest::NAME, Some(serde_json::json!({ "id": id })));
    // A wedged writer cannot extend a deadline or prevent process termination.
    let _ = tokio::time::timeout(Duration::from_millis(100), send_on(shared, &notification.to_value())).await;
}

struct Shared {
    writer: tokio::sync::Mutex<BoxWriter>,
    pending: Pending,
    /// The kit granted `answer.parts` on this connection.
    in_parts: AtomicBool,
    limits: PartLimits,
}

/// The most bytes of an answer that comes in parts (protocol section 4). What a kit sends beyond
/// them is not kept: a faulty one would take the host's memory while its request waits.
#[derive(Clone, Copy)]
struct PartLimits {
    part: usize,
    /// Of one answer, and of all of the connection that are not whole yet.
    whole: usize,
}

const PART_LIMITS: PartLimits = PartLimits { part: answer_parts::MAX_PART_BYTES, whole: answer_parts::MAX_ANSWER_BYTES };

/// One connection to a kit.
pub struct KitClient {
    shared: Arc<Shared>,
    notifications: tokio::sync::Mutex<mpsc::UnboundedReceiver<Notification>>,
    closed: watch::Receiver<bool>,
    request_ids: Arc<AtomicI64>,
}

impl KitClient {
    /// Wraps a connected transport and starts reading from it. The kit's own requests are
    /// answered `-32601`: an agent connection serves none.
    pub fn new(reader: BoxReader, writer: BoxWriter) -> Self {
        Self::serving(reader, writer, None)
    }

    /// [`KitClient::new`] for the host connection: `service` answers the kit's requests, each on
    /// a blocking thread, while the connection goes on reading.
    pub fn serving(reader: BoxReader, writer: BoxWriter, service: Option<Arc<dyn HostService>>) -> Self {
        Self::within(reader, writer, service, PART_LIMITS)
    }

    fn within(reader: BoxReader, writer: BoxWriter, service: Option<Arc<dyn HostService>>, limits: PartLimits) -> Self {
        let shared = Arc::new(Shared {
            writer: tokio::sync::Mutex::new(writer),
            pending: Mutex::new(HashMap::new()),
            in_parts: AtomicBool::new(false),
            limits,
        });
        let (notify_tx, notify_rx) = mpsc::unbounded_channel();
        let (closed_tx, closed_rx) = watch::channel(false);
        tokio::spawn(read_loop(reader, Arc::clone(&shared), notify_tx, closed_tx, service));
        Self { shared, notifications: tokio::sync::Mutex::new(notify_rx), closed: closed_rx, request_ids: Arc::new(AtomicI64::new(1)) }
    }

    /// Connections to one kit share a sequence because kit.progress is broadcast to all of them.
    /// This prevents one connection's progress being mistaken for another connection's request.
    pub fn with_request_ids(mut self, request_ids: Arc<AtomicI64>) -> Self {
        self.request_ids = request_ids;
        self
    }

    /// Sends a typed request with the method's default deadline.
    pub async fn call<M: RequestMethod>(&self, params: &M::Params) -> Result<M::Result, ClientError> {
        self.call_with_timeout::<M>(params, request_timeout(M::NAME)).await
    }

    pub async fn call_with_timeout<M: RequestMethod>(&self, params: &M::Params, limit: Option<Duration>) -> Result<M::Result, ClientError> {
        let value = self.request(M::NAME, serde_json::to_value(params)?, limit).await?;
        Ok(serde_json::from_value(value)?)
    }

    /// Sends a request with raw JSON parameters. When the deadline passes the
    /// request is cancelled with `$/cancelRequest`.
    pub async fn request(&self, method: &str, params: Value, limit: Option<Duration>) -> Result<Value, ClientError> {
        let control = CONTROL.try_with(Clone::clone).ok();
        let cancels = control.as_ref().filter(|control| !control.goes_on()).map(|control| control.cancelled.clone());
        if cancels.as_ref().is_some_and(|cancelled| *cancelled.borrow()) {
            return Err(ClientError::Cancelled);
        }
        let id = RequestId::Number(self.request_ids.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        let progress = control.as_ref().and_then(|control| control.progress.clone());
        self.pending().insert(id.clone(), Waiting { answer: tx, progress, parts: String::new(), initializes: method == Initialize::NAME });
        let mut pending = PendingRequest { shared: Arc::clone(&self.shared), id: id.clone(), complete: false };
        let request = Message::Request(Request { id: id.clone(), method: method.to_owned(), params: Some(params) });
        let exchange = async {
            self.send(&request.to_value()).await?;
            match rx.await {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(error)) => Err(ClientError::Rpc(error)),
                Err(_) => Err(ClientError::Closed),
            }
        };
        let deadline = async {
            match limit {
                Some(limit) => tokio::time::sleep(limit).await,
                None => std::future::pending::<()>().await,
            }
        };
        let cancelled = async {
            match cancels {
                Some(mut cancelled) => {
                    if cancelled.wait_for(|cancelled| *cancelled).await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
                None => std::future::pending::<()>().await,
            }
        };
        let outcome = tokio::select! {
            biased;
            () = cancelled => Err(ClientError::Cancelled),
            () = deadline => Err(ClientError::Timeout(method.to_owned())),
            result = exchange => result,
        };
        self.pending().remove(&id);
        if matches!(outcome, Err(ClientError::Timeout(_) | ClientError::Cancelled)) {
            cancel_on(&self.shared, id).await;
        }
        pending.complete = true;
        outcome
    }

    pub async fn notify<N: NotificationMethod>(&self, params: &N::Params) -> Result<(), ClientError> {
        let notification = Notification::new(N::NAME, Some(serde_json::to_value(params)?));
        self.send(&notification.to_value()).await
    }

    /// Writes one raw frame. Conformance tests use it for malformed input.
    pub async fn send_raw(&self, frame: &[u8]) -> Result<(), ClientError> {
        let mut writer = self.shared.writer.lock().await;
        write_frame_async(&mut *writer, frame)
            .await
            .map_err(|error| if kition_kit_process_protocol::transport::is_disconnect(&error) { ClientError::Closed } else { ClientError::Io(error) })
    }

    async fn send(&self, message: &Value) -> Result<(), ClientError> {
        send_on(&self.shared, message).await
    }

    /// `kit.initialize` followed by the `kit.initialized` notification. The client asks for
    /// `answer.parts` itself, and puts an answer longer than a message together before anyone sees
    /// it: the feature is left out of the result, which says what the kit lists.
    pub async fn initialize(&self, params: &InitializeParams) -> Result<InitializeResult, ClientError> {
        let own = |feature: &String| feature == ANSWER_PARTS_FEATURE;
        let mut asking = params.clone();
        if !asking.features.iter().any(own) {
            asking.features.push(ANSWER_PARTS_FEATURE.to_owned());
        }
        let mut result = self.call::<Initialize>(&asking).await?;
        if !params.features.iter().any(own) {
            result.capabilities.features.retain(|feature| !own(feature));
        }
        self.notify::<Initialized>(&Empty {}).await?;
        Ok(result)
    }

    /// The next notification from the kit, or `None` once the connection closed.
    pub async fn next_notification(&self) -> Option<Notification> {
        self.notifications.lock().await.recv().await
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// Waits until the kit closes the connection, up to `limit`. Returns
    /// whether it closed.
    pub async fn wait_closed(&self, limit: Duration) -> bool {
        let mut closed = self.closed.clone();
        tokio::time::timeout(limit, closed.wait_for(|closed| *closed)).await.is_ok()
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, Waiting>> {
        self.shared.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn send_on(shared: &Shared, message: &Value) -> Result<(), ClientError> {
    let frame = framing::encode(message)?;
    let mut writer = shared.writer.lock().await;
    write_frame_async(&mut *writer, &frame)
        .await
        .map_err(|error| if kition_kit_process_protocol::transport::is_disconnect(&error) { ClientError::Closed } else { ClientError::Io(error) })
}

/// Answers one request from the kit with `service`, off the reading task.
fn answer(shared: &Arc<Shared>, service: Option<&Arc<dyn HostService>>, request: Request) {
    let shared = Arc::clone(shared);
    let service = service.cloned();
    tokio::spawn(async move {
        let Request { id, method, params } = request;
        let outcome = match service {
            None => Err(RpcError::method_not_found(&method)),
            Some(service) => tokio::task::spawn_blocking(move || service.serve(&method, params.unwrap_or_else(|| Value::Object(Default::default()))))
                .await
                .unwrap_or_else(|_| Err(RpcError::internal("the host failed while answering the kit"))),
        };
        let _ = send_on(&shared, &kition_kit_process_protocol::Response { id: Some(id), outcome }.to_value()).await;
    });
}

/// Keeps `part` with the request it answers, which is answered with the last one, or fails with
/// the first that is not taken ([`refused`]) and lets go of the others. A part of an answer nobody
/// waits for any more is dropped.
fn take_part(shared: &Shared, part: &AnswerPartParams) {
    let mut pending = shared.pending.lock().unwrap_or_else(PoisonError::into_inner);
    // Counted anew for each part: whatever ends a request gives back what it kept.
    let kept: usize = pending.values().map(|waiting| waiting.parts.len()).sum();
    let Some(waiting) = pending.get_mut(&part.id) else { return };
    let refused = refused(shared, part, waiting.parts.len(), kept);
    if refused.is_none() {
        waiting.parts.push_str(&part.text);
        if !part.done {
            return;
        }
    }
    let Some(waiting) = pending.remove(&part.id) else { return };
    drop(pending);
    let outcome = refused.map_or_else(|| answer_parts::read(&part.id, &waiting.parts), Err);
    waiting.end(shared, outcome);
}

/// Fails the request that `params`, a part that cannot be read, names: the kit takes it for sent, so
/// nothing else would end a request without a deadline.
fn unreadable_part(shared: &Shared, params: &Value, why: &serde_json::Error) {
    tracing::warn!(target: "kition_kit", "dropped a part of an answer from a kit: {why}");
    let Ok(id) = serde_json::from_value::<RequestId>(params["id"].clone()) else { return };
    let waiting = shared.pending.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
    if let Some(waiting) = waiting {
        waiting.end(shared, Err(RpcError::internal(format!("the kit sent a part of its answer that cannot be read: {why}"))));
    }
}

/// Why `part` is not taken when `before` bytes of its answer are here, of `kept` of all answers.
fn refused(shared: &Shared, part: &AnswerPartParams, before: usize, kept: usize) -> Option<RpcError> {
    let PartLimits { part: most, whole } = shared.limits;
    let length = part.text.len();
    let why = if !shared.in_parts.load(Ordering::Relaxed) {
        "the kit answered in parts on a connection without `answer.parts`".to_owned()
    } else if length > most {
        format!("the kit sent {length} bytes of its answer in one part, which holds {most}")
    } else if before.saturating_add(length) > whole {
        format!(
            "the kit's answer is longer than {whole} bytes, the most in parts: a kit hands a larger file over as its command's `outputs` (file.takeOutput)"
        )
    } else if kept.saturating_add(length) > whole {
        format!("the kit sends several answers in parts at once, which together are longer than {whole} bytes, the most kept for a connection")
    } else {
        return None;
    };
    Some(RpcError::internal(why))
}

async fn read_loop(
    reader: BoxReader,
    shared: Arc<Shared>,
    notifications: mpsc::UnboundedSender<Notification>,
    closed: watch::Sender<bool>,
    service: Option<Arc<dyn HostService>>,
) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        let frame = match read_frame_async(&mut reader, &mut line).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) if error.is_recoverable() => {
                tracing::warn!(target: "kition_kit", "dropped an unreadable frame from a kit: {error}");
                continue;
            }
            Err(_) => break,
        };
        match Message::parse(&frame) {
            Ok(Message::Response(response)) => {
                let Some(id) = response.id else { continue };
                let waiting = shared.pending.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
                if let Some(waiting) = waiting {
                    waiting.end(&shared, response.outcome);
                }
            }
            Ok(Message::Notification(notification)) if notification.method == AnswerPart::NAME => {
                let params = notification.params.unwrap_or_default();
                match AnswerPartParams::deserialize(&params) {
                    Ok(part) => take_part(&shared, &part),
                    Err(why) => unreadable_part(&shared, &params, &why),
                }
            }
            Ok(Message::Notification(notification)) => {
                if notification.method == "kit.progress"
                    && let Some(params) = notification.params.as_ref()
                    && let Ok(progress) = serde_json::from_value::<kition_kit_process_protocol::types::ProgressParams>(params.clone())
                {
                    let pending = shared.pending.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(sender) = pending.get(&progress.token).and_then(|waiting| waiting.progress.as_ref()) {
                        let _ = sender.try_send(progress);
                    }
                }
                let _ = notifications.send(notification);
            }
            Ok(Message::Request(request)) => answer(&shared, service.as_ref(), request),
            Err(_) => {
                tracing::warn!(target: "kition_kit", "dropped a malformed message from a kit")
            }
        }
    }
    // Dropping the senders fails every pending request with `Closed`.
    shared.pending.lock().unwrap_or_else(PoisonError::into_inner).clear();
    let _ = closed.send(true);
}

#[cfg(test)]
mod control_tests {
    use super::*;
    use serde_json::json;

    type PeerReader = BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>;
    type PeerWriter = tokio::io::WriteHalf<tokio::io::DuplexStream>;

    fn pair() -> (Arc<KitClient>, PeerReader, PeerWriter) {
        pair_within(PART_LIMITS)
    }

    fn pair_within(limits: PartLimits) -> (Arc<KitClient>, PeerReader, PeerWriter) {
        let (client, peer) = tokio::io::duplex(8192);
        let (reader, writer) = tokio::io::split(client);
        let (peer_reader, peer_writer) = tokio::io::split(peer);
        (Arc::new(KitClient::within(Box::new(reader), Box::new(writer), None, limits)), BufReader::new(peer_reader), peer_writer)
    }

    async fn next_request(reader: &mut PeerReader) -> Value {
        serde_json::from_str(&read_frame_async(reader, &mut Vec::new()).await.unwrap().unwrap()).unwrap()
    }

    async fn write(writer: &mut PeerWriter, message: Value) {
        write_frame_async(writer, &framing::encode(&message).unwrap()).await.unwrap();
    }

    async fn write_part(writer: &mut PeerWriter, params: Value) {
        write(writer, json!({ "jsonrpc": "2.0", "method": "kit.answerPart", "params": params })).await;
    }

    /// What a kit that grants `features` answers `kit.initialize`.
    fn initialized(features: &[&str]) -> Value {
        let capabilities = json!({ "surfaces": [], "formats": { "open": [], "save": [], "export": [] }, "features": features });
        json!({ "protocolVersion": 1, "kit": { "id": "kit.fake", "version": "1.0.0" }, "capabilities": capabilities })
    }

    fn initialize() -> Value {
        let client = json!({ "name": "test", "version": "1.0.0" });
        json!({ "protocolVersion": 1, "token": "", "role": "agent", "client": client, "features": [ANSWER_PARTS_FEATURE] })
    }

    /// The answer to one request of a kit that sends `parts`, `done` with the last when `whole`, after a
    /// handshake in which it grants them or not.
    async fn answered_in_parts(granted: bool, limits: PartLimits, parts: &[&str], whole: bool) -> Result<Value, ClientError> {
        let (client, mut reader, mut writer) = pair_within(limits);
        let features: &[&str] = if granted { &[ANSWER_PARTS_FEATURE] } else { &[] };
        let peer = async {
            let request = next_request(&mut reader).await;
            write(&mut writer, json!({ "jsonrpc": "2.0", "id": request["id"], "result": initialized(features) })).await;
        };
        let (answer, ()) = tokio::join!(client.request(Initialize::NAME, initialize(), Some(Duration::from_secs(2))), peer);
        answer.unwrap();
        let peer = async {
            assert_eq!(next_request(&mut reader).await["id"], 2);
            for (at, text) in parts.iter().enumerate() {
                write_part(&mut writer, json!({ "id": 2, "text": text, "done": whole && at + 1 == parts.len() })).await;
            }
        };
        let (answer, ()) = tokio::join!(client.request("file.export", json!({}), Some(Duration::from_secs(2))), peer);
        assert!(client.pending().is_empty(), "nothing of the answer is kept");
        answer
    }

    #[tokio::test]
    async fn an_answer_in_parts_past_its_limits_or_not_asked_for_fails_at_once() {
        let text = r#"{"jsonrpc":"2.0","id":2,"result":"movie"}"#;
        let limits = PartLimits { part: 20, whole: text.len() };
        let (first, rest) = text.split_at(20);
        let (second, last) = rest.split_at(20);
        assert_eq!(answered_in_parts(true, limits, &[first, second, last], true).await.unwrap(), "movie", "as long as the limits allow");
        // None of these says it is done, so the kit would go on.
        let long = "a".repeat(21);
        for (granted, parts, says) in [
            (true, vec![first, second, last, "a"], "longer than 41 bytes"),
            (true, vec![first, &long], "21 bytes of its answer in one part, which holds 20"),
            (false, vec![first], "without `answer.parts`"),
        ] {
            let Err(ClientError::Rpc(error)) = answered_in_parts(granted, limits, &parts, false).await else {
                panic!("{says}: the request went on waiting")
            };
            assert!(error.message.contains(says), "{error:?}");
        }
    }

    /// A kit that begins many long answers and ends none keeps the host's memory within one answer's limit:
    /// the part that goes past it fails its own request, and what that one kept is there for the others.
    #[tokio::test]
    async fn the_answers_of_a_connection_that_are_not_whole_share_one_limit() {
        let answer = |id: &Value| json!({ "jsonrpc": "2.0", "id": id, "result": "movie" }).to_string();
        let (client, mut reader, mut writer) = pair_within(PartLimits { part: 20, whole: answer(&json!(2)).len() });
        let peer = async {
            let request = next_request(&mut reader).await;
            write(&mut writer, json!({ "jsonrpc": "2.0", "id": request["id"], "result": initialized(&[ANSWER_PARTS_FEATURE]) })).await;
        };
        let (granted, ()) = tokio::join!(client.request(Initialize::NAME, initialize(), Some(Duration::from_secs(2))), peer);
        granted.unwrap();
        let peer = async {
            let ids = [next_request(&mut reader).await["id"].clone(), next_request(&mut reader).await["id"].clone()];
            let (first, second) = (answer(&ids[0]), answer(&ids[1]));
            write_part(&mut writer, json!({ "id": ids[0], "text": first[..20], "done": false })).await;
            write_part(&mut writer, json!({ "id": ids[1], "text": second[..20], "done": false })).await;
            // Within the limit of its own answer, and past that of the two.
            write_part(&mut writer, json!({ "id": ids[0], "text": first[20..40], "done": false })).await;
            write_part(&mut writer, json!({ "id": ids[1], "text": second[20..40], "done": false })).await;
            write_part(&mut writer, json!({ "id": ids[1], "text": second[40..], "done": true })).await;
            ids
        };
        let ask = || client.request("file.export", json!({}), Some(Duration::from_secs(2)));
        let (one, other, ids) = tokio::join!(ask(), ask(), peer);
        // The requests are sent in either order.
        let (refused, answered) = if ids[0] == 2 { (one, other) } else { (other, one) };
        let Err(ClientError::Rpc(error)) = refused else { panic!("the first answer was kept: {refused:?}") };
        assert!(error.message.contains("together are longer than 41 bytes"), "{error:?}");
        assert_eq!(answered.unwrap(), "movie", "the other one arrives");
        assert!(client.pending().is_empty(), "nothing is kept");
    }

    /// However the handshake is sent, what the kit grants in it holds for the connection.
    #[tokio::test]
    async fn answers_come_in_parts_after_any_handshake_that_grants_them() {
        for handshake in ["initialize", "call", "request"] {
            let (client, mut reader, mut writer) = pair();
            let peer = async {
                let request = next_request(&mut reader).await;
                assert_eq!(request["params"]["features"], json!([ANSWER_PARTS_FEATURE]), "{handshake}");
                write(&mut writer, json!({ "jsonrpc": "2.0", "id": request["id"], "result": initialized(&[ANSWER_PARTS_FEATURE]) })).await;
                let mut request = next_request(&mut reader).await;
                if request["method"] == Initialized::NAME {
                    request = next_request(&mut reader).await;
                }
                let answer = json!({ "jsonrpc": "2.0", "id": request["id"], "result": "movie" }).to_string();
                let (first, last) = answer.split_at(10);
                write_part(&mut writer, json!({ "id": request["id"], "text": first, "done": false })).await;
                write_part(&mut writer, json!({ "id": request["id"], "text": last, "done": true })).await;
            };
            let calls = async {
                let params: InitializeParams = serde_json::from_value(initialize()).unwrap();
                match handshake {
                    "initialize" => drop(client.initialize(&params).await.unwrap()),
                    "call" => drop(client.call::<Initialize>(&params).await.unwrap()),
                    _ => drop(client.request(Initialize::NAME, initialize(), None).await.unwrap()),
                }
                tokio::time::timeout(Duration::from_secs(5), client.request("file.export", json!({}), None)).await.unwrap()
            };
            let (answer, ()) = tokio::join!(calls, peer);
            assert_eq!(answer.unwrap(), "movie", "{handshake}");
        }
    }

    /// A part that is none ends the request it names, which has no deadline of its own, and the
    /// connection goes on.
    #[tokio::test]
    async fn a_part_that_cannot_be_read_fails_the_request_it_names() {
        let (client, mut reader, mut writer) = pair();
        for (nth, part) in [json!({ "text": "{" }), json!({ "text": 5, "done": true }), json!({ "done": "yes" })].into_iter().enumerate() {
            let peer = async {
                let id = next_request(&mut reader).await["id"].clone();
                // One that names no request ends none.
                write_part(&mut writer, json!({ "id": { "of": id }, "text": "", "done": true })).await;
                let mut part = part;
                part["id"] = id;
                write_part(&mut writer, part).await;
            };
            let request = tokio::time::timeout(Duration::from_secs(5), client.request("file.export", json!({}), None));
            let (answer, ()) = tokio::join!(request, peer);
            let Err(ClientError::Rpc(error)) = answer.expect("the request went on waiting") else { panic!("part {nth} was taken") };
            assert!(error.message.contains("cannot be read"), "{error:?}");
            assert!(client.pending().is_empty() && !client.is_closed());
        }
    }

    #[tokio::test]
    async fn progress_is_correlated_and_unrelated_tokens_are_dropped() {
        let (client, mut reader, mut writer) = pair();
        let (_cancel, cancelled) = watch::channel(false);
        let (progress, mut received) = mpsc::channel(4);
        let control = RequestControl::new(cancelled, Some(progress));
        let peer = async {
            let request = read_frame_async(&mut reader, &mut Vec::new()).await.unwrap().unwrap();
            let request: Value = serde_json::from_str(&request).unwrap();
            for token in [json!(999), request["id"].clone()] {
                let frame = framing::encode(&json!({ "jsonrpc": "2.0", "method": "kit.progress", "params": {
                    "token": token, "title": "Saving", "fraction": 0.5, "done": false,
                } }))
                .unwrap();
                write_frame_async(&mut writer, &frame).await.unwrap();
            }
            let frame = framing::encode(&json!({ "jsonrpc": "2.0", "id": request["id"], "result": {} })).unwrap();
            write_frame_async(&mut writer, &frame).await.unwrap();
        };
        let (answer, ()) = tokio::join!(control.scope(client.request("file.save", json!({}), Some(Duration::from_secs(2)))), peer);
        assert_eq!(answer.unwrap(), json!({}));
        assert_eq!(received.try_recv().unwrap().title, "Saving");
        assert!(received.try_recv().is_err());
        assert!(client.pending().is_empty());
    }

    #[tokio::test]
    async fn cancellation_and_timeout_send_the_existing_cancel_message_and_clear_pending() {
        for cancel in [true, false] {
            let (client, mut reader, _writer) = pair();
            let (cancel_tx, cancelled) = watch::channel(false);
            let control = RequestControl::new(cancelled, None);
            let request = control.scope(client.request("command.execute", json!({}), Some(Duration::from_millis(20))));
            let peer = async {
                let request = read_frame_async(&mut reader, &mut Vec::new()).await.unwrap().unwrap();
                let request: Value = serde_json::from_str(&request).unwrap();
                if cancel {
                    cancel_tx.send(true).unwrap();
                }
                let notification =
                    tokio::time::timeout(Duration::from_secs(2), read_frame_async(&mut reader, &mut Vec::new())).await.unwrap().unwrap().unwrap();
                let notification: Value = serde_json::from_str(&notification).unwrap();
                assert_eq!(notification["method"], "$/cancelRequest");
                assert_eq!(notification["params"]["id"], request["id"]);
            };
            let (result, ()) = tokio::join!(request, peer);
            if cancel {
                assert!(matches!(result, Err(ClientError::Cancelled)));
            } else {
                assert!(matches!(result, Err(ClientError::Timeout(_))));
            }
            assert!(client.pending().is_empty());
        }
    }

    #[tokio::test]
    async fn a_call_that_goes_on_is_answered_after_its_cancellation() {
        let (client, mut reader, mut writer) = pair();
        let (cancel, cancelled) = watch::channel(false);
        let control = RequestControl::new(cancelled, None);
        let request = control.scope(async {
            RequestControl::go_on();
            let answer = client.request("command.execute", json!({}), Some(Duration::from_secs(2))).await;
            (answer, RequestControl::is_cancelled())
        });
        let peer = async {
            let request = read_frame_async(&mut reader, &mut Vec::new()).await.unwrap().unwrap();
            let request: Value = serde_json::from_str(&request).unwrap();
            cancel.send(true).unwrap();
            tokio::task::yield_now().await;
            let frame = framing::encode(&json!({ "jsonrpc": "2.0", "id": request["id"], "result": { "changed": true } })).unwrap();
            write_frame_async(&mut writer, &frame).await.unwrap();
        };
        let ((answer, cancelled), ()) = tokio::join!(request, peer);
        assert_eq!(answer.unwrap(), json!({ "changed": true }));
        assert!(cancelled && control.goes_on());
    }

    #[tokio::test]
    async fn a_blocked_writer_is_also_bounded_by_the_request_deadline() {
        let (client, _peer) = tokio::io::duplex(1);
        let (reader, writer) = tokio::io::split(client);
        let client = KitClient::new(Box::new(reader), Box::new(writer));
        let result =
            tokio::time::timeout(Duration::from_secs(2), client.request("kit.ping", json!({}), Some(Duration::from_millis(10)))).await.unwrap();
        assert!(matches!(result, Err(ClientError::Timeout(_))));
        assert!(client.pending().is_empty());
    }
}
