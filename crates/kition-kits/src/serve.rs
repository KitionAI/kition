// Copied from kition-sdk crates/kition-kits/src/serve.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `kition-kits serve`: the Kits Service API, how a host written in any language uses Kition's
//! kits. The host starts one process and speaks newline-delimited JSON-RPC 2.0 on its standard
//! input and output, naming files by workspace paths; this process does everything the Kit Process
//! Protocol asks of a host (launching the kits, serving their `storage.*` with handles, staged and
//! atomic writes with version checks, confinement to the workspace) through [`KitManager`], the
//! same host Kition runs. The methods and their shapes are `contracts/kit/kits-service.schema.json`;
//! `docs/sdk/hosts.md` is the guide.
//!
//! Requests are answered as they finish, not in order; those on one document run, and are answered, in
//! the order they came. When standard input closes, the calls end, every kit is shut down, which saves
//! what it holds, and the process exits, whether or not its host still reads the answers.

use kition_kit_process_protocol::framing::{self, read_frame_async};
use kition_kit_process_protocol::types::{Origin, Password};
use kition_kit_process_protocol::{ErrorReason, Message, Response, RpcError};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::io::BufReader;
use tokio::sync::{mpsc, watch};

use crate::manager::{Caller, KitError, KitManager, TemplateRequest};

/// The Kits Service API's version, answered by `kits.initialize`.
pub const SERVICE_VERSION: u32 = 1;

/// The error code of a kit that is not installed, could not start, or stopped (`data.reason`
/// `kit_unavailable`); the call may succeed once the kit is installed or on a retry.
pub const KIT_UNAVAILABLE: i64 = -32050;

/// The error codes of `template.new`'s refusals (`KitTemplates 1.0` section 10): the Kit Process
/// Protocol answers them as -32050 and -32051, which this service gives `kit_unavailable` and
/// `call_timeout`, so the service answers them under codes of its own, the reason unchanged.
pub const TEMPLATE_UNSUPPORTED: i64 = -32053;
/// See [`TEMPLATE_UNSUPPORTED`]: `template_invalid`.
pub const TEMPLATE_INVALID: i64 = -32054;

/// `error` as the own error of a premise plan's step `step` (`data.step`), when it is one.
fn at_step(error: RpcError, step: Option<usize>) -> RpcError {
    match step {
        Some(step) => error.at_step(step),
        None => error,
    }
}

/// A failure of the kits as the service answers it: the Kit Process Protocol's code and reason when
/// the kit gave one (`file_conflict`, `command_not_found`, …), else the service's own.
pub fn service_error(error: &KitError) -> RpcError {
    let detail = error.to_string();
    let with =
        |code: i64, reason: &str| RpcError { code, message: reason.replace('_', " "), data: Some(json!({ "reason": reason, "detail": detail })) };
    match error {
        // The read's own failure, its code and reason kept, says the file was saved.
        KitError::Saved(inner) => {
            let mut rpc = service_error(inner);
            if let Some(Value::Object(data)) = rpc.data.as_mut() {
                data.insert("detail".into(), json!(detail));
                data.insert("saved".into(), json!(true));
            }
            rpc
        }
        KitError::Kit { reason: Some(ErrorReason::TemplateUnsupported), .. } => with(TEMPLATE_UNSUPPORTED, "template_unsupported"),
        KitError::Kit { reason: Some(ErrorReason::TemplateInvalid), .. } => with(TEMPLATE_INVALID, "template_invalid"),
        KitError::Kit { reason: Some(reason), errors, step, .. } => {
            let mut rpc = RpcError::kit_detail(*reason, detail);
            if let Some(Value::Object(data)) = rpc.data.as_mut()
                && !errors.is_empty()
            {
                data.insert("errors".into(), Value::Array(errors.clone()));
            }
            at_step(rpc, *step)
        }
        KitError::Kit { reason: None, step, .. } => at_step(with(RpcError::INTERNAL_ERROR, "kit_error"), *step),
        KitError::Model { code, index, message, step } => {
            let mut rpc = RpcError::kit_detail(ErrorReason::InvalidParams, message.clone());
            if let Some(Value::Object(data)) = rpc.data.as_mut() {
                data.insert("model".into(), json!({ "code": code, "index": index, "message": message }));
            }
            at_step(rpc, *step)
        }
        KitError::NotAllowed(_) => RpcError::kit_detail(ErrorReason::FileNotAllowed, detail),
        KitError::UnknownKit(_) => with(RpcError::INVALID_PARAMS, "unknown_kit"),
        KitError::InvalidPath(_) => with(RpcError::INVALID_PARAMS, "invalid_path"),
        KitError::NoWorkspace => with(RpcError::INVALID_REQUEST, "no_workspace"),
        KitError::Timeout { .. } => with(-32051, "call_timeout"),
        KitError::MemoryLimit { .. } => with(-32052, "memory_limit"),
        KitError::Cancelled => RpcError::kit(ErrorReason::RequestCancelled),
        KitError::NotInstalled { .. }
        | KitError::Launch { .. }
        | KitError::VersionMismatch { .. }
        | KitError::Stopped { .. }
        | KitError::Unavailable(_) => with(KIT_UNAVAILABLE, "kit_unavailable"),
    }
}

fn params<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|error| RpcError::invalid_params(error.to_string()))
}

fn to_value(value: impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|error| RpcError::internal(error.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PathParams {
    path: String,
    #[serde(default)]
    options: Map<String, Value>,
}

/// `documents.open`: `password` for an encrypted file, kept in memory only.
#[derive(Deserialize)]
struct OpenParams {
    path: String,
    #[serde(default)]
    password: Option<Password>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentParams {
    kit: String,
    document_id: String,
    #[serde(default)]
    discard_changes: bool,
    #[serde(default)]
    max_size: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveAsParams {
    kit: String,
    document_id: String,
    path: String,
    #[serde(default)]
    format: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandsListParams {
    kit: String,
    #[serde(default)]
    document_id: Option<String>,
    #[serde(default)]
    query: Option<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum ServiceOrigin {
    User,
    Agent,
    System,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExecuteParams {
    kit: String,
    document_id: String,
    command: String,
    #[serde(default)]
    params: Map<String, Value>,
    #[serde(default = "user")]
    origin: ServiceOrigin,
    #[serde(default)]
    origin_label: Option<String>,
}

/// `template.new`: the new file `path` from the workspace file `template`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TemplateNewParams {
    template: String,
    path: String,
    #[serde(default)]
    kit: Option<String>,
    #[serde(flatten)]
    request: TemplateRequest,
}

fn user() -> ServiceOrigin {
    ServiceOrigin::User
}

/// The kits this service knows, with whether each is installed.
fn kits_list(kits: &KitManager) -> Value {
    json!({ "kits": kits.statuses() })
}

/// Answers one request.
pub async fn handle(kits: &KitManager, method: &str, request: Value) -> Result<Value, RpcError> {
    let key = kits.document_key(if method == "tools.call" { &request["arguments"] } else { &request });
    kits.in_document(key, handle_inner(kits, method, request)).await
}

async fn handle_inner(kits: &KitManager, method: &str, request: Value) -> Result<Value, RpcError> {
    let failed = |error: KitError| service_error(&error);
    match method {
        "kits.initialize" => {
            let mut answer = kits_list(kits);
            answer["serviceVersion"] = json!(SERVICE_VERSION);
            answer["protocolVersion"] = json!(kition_kit_process_protocol::PROTOCOL_VERSION);
            answer["workspace"] = json!(kits.workspace_dir().is_some());
            Ok(answer)
        }
        "kits.list" => Ok(kits_list(kits)),
        "kits.ping" => Ok(json!({})),
        "documents.open" => {
            let open: OpenParams = params(request)?;
            let opened = match &open.password {
                Some(password) => kits.open_with_password(Caller::User, &open.path, password.reveal()).await,
                None => kits.open(Caller::User, &open.path).await,
            };
            to_value(opened.map_err(failed)?)
        }
        "documents.create" => {
            let create: PathParams = params(request)?;
            to_value(kits.create_at(Caller::User, &create.path, create.options).await.map_err(failed)?)
        }
        "documents.get" => {
            let document: DocumentParams = params(request)?;
            to_value(kits.document(Caller::User, &document.kit, &document.document_id).await.map_err(failed)?)
        }
        "documents.save" => {
            let document: DocumentParams = params(request)?;
            to_value(kits.save(Caller::User, &document.kit, &document.document_id).await.map_err(failed)?)
        }
        "documents.saveAs" => {
            let save: SaveAsParams = params(request)?;
            to_value(kits.save_as(Caller::User, &save.kit, &save.document_id, &save.path, save.format.as_deref()).await.map_err(failed)?)
        }
        "template.new" => {
            let new: TemplateNewParams = params(request)?;
            to_value(kits.instantiate(Caller::User, new.kit.as_deref(), &new.template, &new.path, new.request).await.map_err(failed)?)
        }
        "documents.reload" => {
            let document: DocumentParams = params(request)?;
            to_value(kits.reload(&document.kit, &document.document_id).await.map_err(failed)?)
        }
        "documents.changedOnDisk" => {
            let changed: PathParams = params(request)?;
            kits.changed_on_disk(&changed.path).await;
            Ok(json!({}))
        }
        "documents.close" => {
            let document: DocumentParams = params(request)?;
            kits.close(&document.kit, &document.document_id, document.discard_changes).await.map_err(failed)?;
            Ok(json!({}))
        }
        "documents.preview" => {
            let document: DocumentParams = params(request)?;
            let png = kits.preview(&document.kit, &document.document_id, document.max_size.unwrap_or(1024)).await.map_err(failed)?;
            Ok(json!({ "mimeType": "image/png", "data": kition_kit_process_protocol::base64::encode(&png) }))
        }
        "documents.check" => {
            let document: DocumentParams = params(request)?;
            let answer = kits.check(Caller::User, &document.kit, &document.document_id).await.map_err(failed)?;
            Ok(answer.unwrap_or_else(|| json!({ "diagnostics": [] })))
        }
        "command.list" => {
            let list: CommandsListParams = params(request)?;
            let commands = kits.commands(Caller::User, &list.kit, list.document_id.as_deref(), list.query.as_deref()).await.map_err(failed)?;
            Ok(json!({ "commands": commands }))
        }
        "command.execute" => {
            let execute: ExecuteParams = params(request)?;
            let (caller, origin) = match execute.origin {
                ServiceOrigin::User => (Caller::User, Origin::User),
                ServiceOrigin::Agent => (Caller::Agent, Origin::Agent),
                ServiceOrigin::System => (Caller::User, Origin::System),
            };
            let label = execute.origin_label.as_deref();
            to_value(
                kits.execute_as(caller, origin, label, &execute.kit, &execute.document_id, &execute.command, execute.params).await.map_err(failed)?,
            )
        }
        "model.describe" | "model.batch" => {
            let Value::Object(mut fields) = request else { return Err(RpcError::invalid_params("params is an object")) };
            let kit =
                fields.remove("kit").and_then(|kit| kit.as_str().map(str::to_owned)).ok_or_else(|| RpcError::invalid_params("`kit` is a kit id"))?;
            let document = fields
                .remove("documentId")
                .and_then(|id| id.as_str().map(str::to_owned))
                .ok_or_else(|| RpcError::invalid_params("`documentId` is a string"))?;
            kits.model(Caller::User, &kit, &document, method, fields).await.map_err(failed)
        }
        // The kits' agent tools, as an MCP server lists and runs them, for a host's own agent.
        "tools.list" | "tools.call" => {
            let mcp = if method == "tools.list" { "tools/list" } else { "tools/call" };
            // A connection of its own: calls on several documents run at once, and their id here is one.
            let message = json!({ "jsonrpc": "2.0", "id": 0, "method": mcp, "params": request });
            let answer = crate::mcp::handle_in(kits, &crate::mcp::Session::single_message(), &message, crate::tools::CallOptions::default()).await;
            match answer {
                Some(answer) if answer.get("error").is_some() => {
                    Err(serde_json::from_value(answer["error"].clone()).unwrap_or_else(|_| RpcError::internal("the tool failed")))
                }
                Some(answer) => Ok(answer["result"].clone()),
                None => Err(RpcError::internal("the tool answered nothing")),
            }
        }
        method => Err(RpcError::method_not_found(method)),
    }
}

/// Serves requests read from `reader` and writes the answers to `writer`, each request in its own
/// task. Ends when `reader` closes, after shutting every kit down.
pub async fn serve<R, W>(kits: KitManager, reader: R, writer: W) -> std::io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (send, answers) = mpsc::channel::<Value>(128);
    let (reading, read) = watch::channel(());
    let writing = tokio::spawn(crate::answers::write(writer, answers, read, |message| framing::encode(&message).unwrap_or_default()));
    // From a task of its own, as every answer: the input is read on, and its end seen, whatever the host reads.
    let answer = |message: Value| {
        let send = send.clone();
        async move {
            let _ = send.send(message).await;
        }
    };
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut running = tokio::task::JoinSet::new();
    let ended = loop {
        while running.try_join_next().is_some() {}
        let frame = match read_frame_async(&mut reader, &mut line).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break Ok(()),
            Err(error) if error.is_recoverable() => {
                running.spawn(answer(Response { id: None, outcome: Err(RpcError::parse_error()) }.to_value()));
                continue;
            }
            Err(error) => break Err(std::io::Error::other(error.to_string())),
        };
        match Message::parse(&frame) {
            Err(reply) => {
                running.spawn(answer(reply.to_value()));
            }
            // A notification or an answer asks for nothing.
            Ok(Message::Notification(_) | Message::Response(_)) => {}
            Ok(Message::Request(request)) => {
                let params = request.params.unwrap_or_else(|| Value::Object(Map::new()));
                let key = kits.document_key(if request.method == "tools.call" { &params["arguments"] } else { &params });
                let admission = key.map(|key| {
                    let ticket = kits.inner.documents.reserve(&key);
                    (key, ticket)
                });
                let kits = kits.clone();
                let send = send.clone();
                running.spawn(async move {
                    let (key, mut ticket) = admission.unzip();
                    if let Some(ticket) = &mut ticket {
                        ticket.enter().await;
                    }
                    let outcome = match key {
                        Some(key) => {
                            crate::control::DOCUMENT.scope(crate::control::Operation::new(key), handle(&kits, &request.method, params)).await
                        }
                        None => handle(&kits, &request.method, params).await,
                    };
                    let _ = send.send(Response { id: Some(request.id), outcome }.to_value()).await;
                    // The document's next call begins once this answer is in line: a host reads a save's
                    // `dirty: false` before what an edit after it answers.
                    drop(ticket);
                });
            }
        }
    };
    drop(reading);
    while running.join_next().await.is_some() {}
    let lost = kits.shutdown().await;
    drop(send);
    // A host that is gone hears no answer; nothing is lost by it.
    let _ = writing.await;
    ended.and(crate::control::ended(&lost))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A template refusal is answered under the service's own code, apart from the codes it gives
    /// `kit_unavailable`, `call_timeout` and `memory_limit`; any other kit reason keeps its code.
    #[test]
    fn template_refusals_have_codes_of_their_own() {
        let kit = |reason| KitError::Kit { reason: Some(reason), message: "refused".into(), errors: Vec::new(), step: None };
        let answered = |error: &KitError| {
            let rpc = service_error(error);
            (rpc.code, rpc.data.as_ref().and_then(|data| data["reason"].as_str().map(str::to_owned)))
        };
        assert_eq!(answered(&kit(ErrorReason::TemplateUnsupported)), (TEMPLATE_UNSUPPORTED, Some("template_unsupported".into())));
        assert_eq!(answered(&kit(ErrorReason::TemplateInvalid)), (TEMPLATE_INVALID, Some("template_invalid".into())));
        assert_eq!(answered(&KitError::Unavailable("gone".into())), (KIT_UNAVAILABLE, Some("kit_unavailable".into())));
        let codes = [TEMPLATE_UNSUPPORTED, TEMPLATE_INVALID, KIT_UNAVAILABLE, -32051, -32052];
        assert!(codes.iter().enumerate().all(|(at, code)| !codes.iter().take(at).any(|other| other == code)));
        assert_eq!(answered(&kit(ErrorReason::FileConflict)).0, ErrorReason::FileConflict.code());
    }
}
