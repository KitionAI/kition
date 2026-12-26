//! JSON-RPC 2.0 over a child process's stdin and stdout, one message per
//! line: the transport of the Agent Client Protocol. Responses settle the
//! request that waits for them; the agent's own requests and notifications
//! go to `incoming`.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

/// A message the agent sent that is not a response.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    /// A request the client must answer with `Connection::respond`.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
}

/// An error response, or the connection failing.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// The JSON-RPC code ACP uses when the agent needs the user to sign in.
pub const AUTH_REQUIRED: i64 = -32000;
const CLOSED: i64 = -32099;
/// How large an agent's log may be when the agent starts.
const MAX_LOG_BYTES: u64 = 4 << 20;
/// The JSON-RPC code of a request nobody waits for any more.
const REQUEST_CANCELLED: i64 = -32800;

/// Where requests are written: the child's stdin, or a pipe in tests.
pub type Writer = Box<dyn tokio::io::AsyncWrite + Send + Unpin>;

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// One agent process.
pub struct Connection {
    stdin: tokio::sync::Mutex<Writer>,
    pending: Pending,
    next_id: AtomicI64,
    child: Mutex<Option<Child>>,
}

impl Connection {
    /// Starts `program` in `cwd` and returns the connection and the stream
    /// of its incoming messages. stderr is appended to `log`, if given; a
    /// log of more than `MAX_LOG_BYTES` is started anew, the last one kept.
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &[(String, String)],
        log: Option<&Path>,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Incoming>), String> {
        let stderr = match log.and_then(|path| {
            if std::fs::metadata(path).is_ok_and(|meta| meta.len() > MAX_LOG_BYTES) {
                let _ = std::fs::rename(path, path.with_extension("old.log"));
            }
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()
        }) {
            Some(file) => Stdio::from(file),
            None => Stdio::null(),
        };
        let mut child = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .envs(env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("could not start {}: {error}", program.display()))?;
        let stdin = child.stdin.take().ok_or("the agent has no stdin")?;
        let stdout = child.stdout.take().ok_or("the agent has no stdout")?;
        Ok(Self::over(Box::new(stdin), stdout, Some(child)))
    }

    /// A connection over `stdin` and `stdout`; `child` is killed with it.
    pub fn over(
        stdin: Writer,
        stdout: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        child: Option<Child>,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<Incoming>) {
        let pending: Pending = Arc::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let readers = pending.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).split(b'\n');
            while let Ok(Some(line)) = lines.next_segment().await {
                let line = String::from_utf8_lossy(&line);
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                route(&readers, &tx, message);
            }
            // The process is gone: fail every waiting request.
            let waiters: Vec<_> = readers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .drain()
                .collect();
            for (_, waiter) in waiters {
                let _ = waiter.send(Err(RpcError {
                    code: CLOSED,
                    message: "the agent closed the connection".into(),
                }));
            }
        });
        let connection = Self {
            stdin: tokio::sync::Mutex::new(stdin),
            pending,
            next_id: AtomicI64::new(1),
            child: Mutex::new(child),
        };
        (Arc::new(connection), rx)
    }

    async fn write(&self, message: &Value) -> Result<(), RpcError> {
        let mut line = serde_json::to_vec(message).map_err(|error| RpcError {
            code: CLOSED,
            message: error.to_string(),
        })?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        let written = async {
            stdin.write_all(&line).await?;
            stdin.flush().await
        };
        written.await.map_err(|error| RpcError {
            code: CLOSED,
            message: format!("the agent closed the connection: {error}"),
        })
    }

    /// Sends a request and waits for its response.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, sender);
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(error) = self.write(&message).await {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            return Err(error);
        }
        receiver.await.unwrap_or_else(|_| {
            Err(RpcError {
                code: CLOSED,
                message: "the agent closed the connection".into(),
            })
        })
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .await
    }

    /// Answers one of the agent's requests.
    pub async fn respond(&self, id: Value, result: Result<Value, RpcError>) {
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({
                "jsonrpc": "2.0", "id": id,
                "error": { "code": error.code, "message": error.message },
            }),
        };
        let _ = self.write(&message).await;
    }

    /// Answers a request that belongs to no running turn.
    pub async fn refuse_late(&self, id: Value) {
        let error = RpcError {
            code: REQUEST_CANCELLED,
            message: "the turn has ended".into(),
        };
        self.respond(id, Err(error)).await;
    }

    /// Drops what the agent sent since its last turn ended: it is no part of the next one.
    pub async fn drop_late(&self, incoming: &mut mpsc::UnboundedReceiver<Incoming>) {
        while let Ok(message) = incoming.try_recv() {
            if let Incoming::Request { id, .. } = message {
                self.refuse_late(id).await;
            }
        }
    }

    /// Whether the process is still running.
    pub fn is_alive(&self) -> bool {
        match self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    /// Stops the process.
    pub fn kill(&self) {
        if let Some(mut child) = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = child.start_kill();
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Settles a response, or hands a request or notification to `incoming`.
fn route(pending: &Pending, incoming: &mpsc::UnboundedSender<Incoming>, message: Value) {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id").filter(|id| !id.is_null()).cloned();
    match (method, id) {
        (Some(method), Some(id)) => {
            let _ = incoming.send(Incoming::Request {
                id,
                method: method.to_owned(),
                params: message.get("params").cloned().unwrap_or(Value::Null),
            });
        }
        (Some(method), None) => {
            let _ = incoming.send(Incoming::Notification {
                method: method.to_owned(),
                params: message.get("params").cloned().unwrap_or(Value::Null),
            });
        }
        (None, Some(id)) => {
            let Some(id) = id.as_i64() else { return };
            let waiter = pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            if let Some(waiter) = waiter {
                let result = match message.get("error") {
                    Some(error) => Err(RpcError {
                        code: error.get("code").and_then(Value::as_i64).unwrap_or(-32603),
                        message: error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("request failed")
                            .to_owned(),
                    }),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = waiter.send(result);
            }
        }
        (None, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn routes_responses_requests_and_notifications() {
        let pending: Pending = Arc::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (sender, receiver) = oneshot::channel();
        pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(4, sender);
        route(
            &pending,
            &tx,
            json!({ "jsonrpc": "2.0", "id": 4, "result": { "ok": true } }),
        );
        assert_eq!(receiver.await.ok(), Some(Ok(json!({ "ok": true }))));
        route(
            &pending,
            &tx,
            json!({ "jsonrpc": "2.0", "id": "p1", "method": "session/request_permission", "params": {} }),
        );
        route(
            &pending,
            &tx,
            json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "a": 1 } }),
        );
        assert_eq!(
            rx.recv().await,
            Some(Incoming::Request {
                id: json!("p1"),
                method: "session/request_permission".into(),
                params: json!({}),
            })
        );
        assert_eq!(
            rx.recv().await,
            Some(Incoming::Notification {
                method: "session/update".into(),
                params: json!({ "a": 1 }),
            })
        );
    }

    #[tokio::test]
    async fn error_responses_carry_their_code() {
        let pending: Pending = Arc::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        let (sender, receiver) = oneshot::channel();
        pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(1, sender);
        route(
            &pending,
            &tx,
            json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32000, "message": "Authentication required" } }),
        );
        assert_eq!(
            receiver.await.ok(),
            Some(Err(RpcError {
                code: AUTH_REQUIRED,
                message: "Authentication required".into(),
            }))
        );
    }

    #[tokio::test]
    async fn a_line_that_is_no_text_does_not_end_the_connection() {
        let (stdin, mut sent) = tokio::io::duplex(1024);
        let (mut stdout, received) = tokio::io::duplex(1024);
        let (conn, _incoming) = Connection::over(Box::new(stdin), received, None);
        tokio::spawn(async move {
            let _ = BufReader::new(&mut sent).lines().next_line().await;
            let answer = b"\xff\xfe starting\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n";
            let _ = stdout.write_all(answer).await;
            std::future::pending::<()>().await;
        });
        assert_eq!(conn.request("initialize", json!({})).await, Ok(json!({})));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_large_log_is_started_anew() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let log = dir.path().join("grok.log");
        std::fs::write(&log, vec![b'x'; 5 << 20]).unwrap_or_else(|error| panic!("{error}"));
        let program = Path::new("/bin/sh");
        let args = ["-c".to_owned(), "echo ready >&2; cat".to_owned()];
        for _ in 0..2 {
            let started = Connection::spawn(program, &args, dir.path(), &[], Some(&log));
            assert!(started.is_ok());
            let mut text = String::new();
            for _ in 0..100 {
                text = std::fs::read_to_string(&log).unwrap_or_default();
                if text.len() < 100 && text.ends_with("ready\n") {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert!(text.len() < 100, "{} bytes", text.len());
            assert!(text.starts_with("ready"));
        }
        let earlier = std::fs::metadata(dir.path().join("grok.old.log"));
        assert_eq!(earlier.map(|meta| meta.len()).unwrap_or_default(), 5 << 20);
    }
}
