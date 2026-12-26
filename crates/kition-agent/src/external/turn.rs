//! Writes an external agent's turn into the session log the way Kition
//! Agent's turns are written, whatever protocol the agent speaks: text
//! streams as assistant-stream frames and settles as `assistant/message`,
//! tool calls become `tool/call` and `tool/result`, plans `todo/write`, and
//! permission requests `approval/asked` and `approval/decided`. A new step
//! starts whenever the agent writes text after a tool call.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use kition_core::now_millis;
use kition_harness::cancel::Cancel;
use kition_harness::driver::{
    AssistantStreamFrame, Live, LiveSink, StreamOutcome, append_live, next_turn, open_turn,
};
use kition_harness::events::{
    ApprovalOption, ApprovalOutcome, ContentBlock, EventBody, QueuedMessage, SessionEvent,
    TodoItem, TurnEndReason,
};
use kition_harness::llm::StreamChunk;
use kition_harness::log::SessionLog;
use serde_json::{Value, json};
use tokio::sync::oneshot;

/// How long a permission request waits for the user before it is rejected.
const APPROVAL_WAIT: Duration = Duration::from_secs(600);

/// Registers a wait for the user's answer to the permission request of a
/// tool call.
pub type Ask = Arc<dyn Fn(&str) -> oneshot::Receiver<String> + Send + Sync>;

/// What one turn writes to and reads from.
pub struct TurnIo {
    pub log: Arc<dyn SessionLog>,
    /// The session's log key.
    pub key: String,
    pub live: LiveSink,
    pub revision: Arc<AtomicU64>,
    /// The agent id, logged as the provider of each reply.
    pub provider: String,
    pub cancel: Cancel,
    /// Registers a wait for the user's answer to a permission request.
    pub ask: Ask,
}

/// A tool call as the agent described it so far.
#[derive(Debug, Default, Clone)]
pub struct ToolState {
    /// `agent_<kind>`: `agent_read`, `agent_execute`, `agent_edit`, ...
    pub name: String,
    pub title: String,
    pub input: Value,
    /// Text the agent showed for the call (output, diff summaries).
    pub content: Vec<String>,
    /// The call's raw output, when the agent gave one.
    pub output: Value,
    pub(super) settled: bool,
}

/// One turn while it runs.
pub struct TurnWriter<'a> {
    pub io: &'a TurnIo,
    model: String,
    turn: u32,
    step: u32,
    /// The text of this step, and the attempt that streams it.
    text: String,
    attempt: Option<(String, u64)>,
    /// Whether this step's `assistant/message` is in the log.
    committed: bool,
    tools: HashMap<String, ToolState>,
    /// Every text the agent wrote this turn, for the session title.
    reply: String,
    /// Whether the turn and its first step are in the log.
    opened: bool,
}

impl<'a> TurnWriter<'a> {
    /// A turn after the ones in the log; the stream says `running`.
    pub fn new(io: &'a TurnIo, model: &str) -> Self {
        let events = io
            .log
            .read_kinds(&io.key, &["turn/start"])
            .unwrap_or_default();
        (io.live)(Live::Status { running: true });
        Self {
            io,
            model: model.to_owned(),
            turn: next_turn(&events),
            step: 1,
            text: String::new(),
            attempt: None,
            committed: false,
            tools: HashMap::new(),
            reply: String::new(),
            opened: false,
        }
    }

    fn append(&self, body: EventBody) -> Result<SessionEvent, String> {
        append_live(self.io.log.as_ref(), &self.io.key, &self.io.live, body)
    }

    fn frame(&self, frame: AssistantStreamFrame) {
        (self.io.live)(Live::AssistantStream(frame));
    }

    fn next_revision(&self) -> u64 {
        self.io.revision.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn start_step(&mut self) -> Result<(), String> {
        self.append(EventBody::StepStart {
            turn: self.turn,
            step: self.step,
        })?;
        self.text.clear();
        self.committed = false;
        self.attempt = None;
        Ok(())
    }

    /// Opens the turn with the user's message.
    pub fn open(&mut self, message: QueuedMessage) -> Result<(), String> {
        open_turn(
            self.io.log.as_ref(),
            &self.io.key,
            &self.io.live,
            self.turn,
            Some(&message),
        )?;
        self.start_step()?;
        self.opened = true;
        self.append(EventBody::UserMessage {
            id: message.id,
            content: message.content,
            source: message.source,
        })
        .map(|_| ())
    }

    /// Streams `text` into this step, opening a new step when this one
    /// already handed off to tools.
    pub fn text(&mut self, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        if self.committed {
            self.append(EventBody::StepEnd {
                turn: self.turn,
                step: self.step,
            })?;
            self.step += 1;
            self.start_step()?;
        }
        if self.attempt.is_none() {
            let id = format!("{}#{}.{}", self.io.key, self.turn, self.step);
            self.frame(AssistantStreamFrame::Start {
                attempt_id: id.clone(),
                revision: self.next_revision(),
                turn: self.turn,
                step: self.step,
            });
            self.attempt = Some((id, 0));
        }
        if let Some((id, index)) = &mut self.attempt {
            let frame = AssistantStreamFrame::Chunk {
                attempt_id: id.clone(),
                revision: self.io.revision.fetch_add(1, Ordering::SeqCst) + 1,
                index: *index,
                time: now_millis(),
                chunk: StreamChunk::TextDelta {
                    index: 0,
                    text: text.to_owned(),
                },
            };
            *index += 1;
            (self.io.live)(Live::AssistantStream(frame));
        }
        self.text.push_str(text);
        self.reply.push_str(text);
        Ok(())
    }

    /// Logs this step's `assistant/message`, once.
    pub fn commit(&mut self, stop_reason: &str) -> Result<(), String> {
        if self.committed {
            return Ok(());
        }
        self.committed = true;
        let content = std::mem::take(&mut self.text);
        let appended = self.append(EventBody::AssistantMessage {
            turn: self.turn,
            step: self.step,
            content,
            tool_calls: Vec::new(),
            stop_reason: stop_reason.to_owned(),
            provider: self.io.provider.clone(),
            model: self.model.clone(),
            raw_items: Vec::new(),
            usage: None,
        });
        if let Some((id, index)) = self.attempt.take() {
            let outcome = match &appended {
                Ok(event) => StreamOutcome::Committed {
                    event_type: event.body.kind().to_owned(),
                    seq: event.seq,
                },
                Err(_) => StreamOutcome::Abandoned,
            };
            self.frame(AssistantStreamFrame::End {
                attempt_id: id,
                revision: self.next_revision(),
                index,
                outcome,
            });
        }
        appended.map(|_| ())
    }

    /// The tool call `call_id`, if the agent started it this turn.
    pub fn tool(&self, call_id: &str) -> Option<&ToolState> {
        self.tools.get(call_id)
    }

    /// Logs a new tool call; a call already started is left alone.
    pub fn tool_started(&mut self, call_id: &str, state: ToolState) -> Result<(), String> {
        if call_id.is_empty() || self.tools.contains_key(call_id) {
            return Ok(());
        }
        self.commit("tool_use")?;
        self.append(EventBody::ToolCall {
            turn: self.turn,
            step: self.step,
            call_id: call_id.to_owned(),
            name: state.name.clone(),
            arguments: json!({ "title": state.title, "input": state.input }),
            hosted: false,
        })?;
        self.tools.insert(call_id.to_owned(), state);
        Ok(())
    }

    /// Changes what is known about a started call.
    pub fn tool_update(&mut self, call_id: &str, update: impl FnOnce(&mut ToolState)) {
        if let Some(state) = self.tools.get_mut(call_id) {
            update(state);
        }
    }

    /// Logs the call's result, once.
    pub fn tool_settled(&mut self, call_id: &str, failed: bool) -> Result<(), String> {
        let Some(state) = self.tools.get_mut(call_id) else {
            return Ok(());
        };
        if state.settled {
            return Ok(());
        }
        state.settled = true;
        let text = state.content.join("\n");
        let output = if state.output.is_null() {
            json!(text)
        } else {
            state.output.clone()
        };
        let body = EventBody::ToolResult {
            turn: self.turn,
            step: self.step,
            call_id: call_id.to_owned(),
            name: state.name.clone(),
            value: if failed {
                Value::Null
            } else {
                json!({ "name": state.name, "summary": state.title, "output": output })
            },
            content: vec![ContentBlock::text(text)],
            is_error: failed,
            meta: Some(
                json!({ "kind": "agent.tool", "agent": self.io.provider, "title": state.title }),
            ),
            hosted: false,
        };
        self.append(body).map(|_| ())
    }

    /// Logs the agent's whole plan.
    pub fn plan(&self, todos: Vec<TodoItem>) -> Result<(), String> {
        self.append(EventBody::TodoWrite { todos }).map(|_| ())
    }

    /// Asks the user about the call `call_id` with the agent's `options`
    /// and logs the answer. `None` when nobody answered: the turn was
    /// stopped, or the log could not be written. After 10 minutes the
    /// first reject option answers.
    pub async fn ask(
        &mut self,
        call_id: &str,
        options: &[ApprovalOption],
    ) -> Option<ApprovalOption> {
        let state = self.tools.get(call_id);
        let approval = format!("approval:{call_id}");
        let asked = self.append(EventBody::ApprovalAsked {
            id: approval.clone(),
            tool_name: state.map(|state| state.name.clone()).unwrap_or_default(),
            call_id: call_id.to_owned(),
            reason: state.map(|state| state.title.clone()).unwrap_or_default(),
            options: options.to_vec(),
        });
        let answer = if asked.is_err() || self.io.cancel.is_cancelled() {
            None
        } else {
            let waiting = (self.io.ask)(call_id);
            tokio::select! {
                answer = waiting => answer.ok(),
                () = self.io.cancel.cancelled() => None,
                () = tokio::time::sleep(APPROVAL_WAIT) => {
                    options.iter().find(|option| option.kind.starts_with("reject")).map(|option| option.id.clone())
                }
            }
        };
        let chosen =
            answer.and_then(|answer| options.iter().find(|option| option.id == answer).cloned());
        let outcome = match &chosen {
            Some(option) if option.kind.starts_with("allow") => ApprovalOutcome::AllowedOnce,
            Some(_) => ApprovalOutcome::Rejected,
            None => ApprovalOutcome::Cancelled,
        };
        let _ = self.append(EventBody::ApprovalDecided {
            id: approval,
            outcome,
        });
        chosen
    }

    /// Ends the turn: the last step's message and `step/end` (when the
    /// turn opened), then `turn/end`; the stream says `idle`. Returns how
    /// it ended and the agent's reply text.
    pub fn finish(
        mut self,
        ended: Result<(TurnEndReason, String), String>,
    ) -> (TurnEndReason, String) {
        let (reason, error) = match ended {
            Ok(ended) => ended,
            Err(error) => (TurnEndReason::Failed, error),
        };
        let stop = match reason {
            TurnEndReason::Completed => "end_turn",
            TurnEndReason::Cancelled => "cancelled",
            _ => "error",
        };
        if self.opened {
            let _ = self.commit(stop);
            let _ = self.append(EventBody::StepEnd {
                turn: self.turn,
                step: self.step,
            });
        }
        let _ = self.append(EventBody::TurnEnd {
            turn: self.turn,
            reason,
            error,
        });
        (self.io.live)(Live::Status { running: false });
        (reason, self.reply)
    }
}

/// Logs a turn that was stopped before its message reached the agent.
pub fn stopped_before_start(io: &TurnIo, message: QueuedMessage) {
    let mut writer = TurnWriter::new(io, "");
    let ended = writer
        .open(message)
        .map(|()| (TurnEndReason::Cancelled, String::new()));
    writer.finish(ended);
}

/// The three answers Kition offers when the agent names none: allow once,
/// allow for the session, reject.
pub fn standard_options() -> Vec<ApprovalOption> {
    [
        ("accept", "Allow once", "allow_once"),
        (
            "acceptForSession",
            "Allow for this conversation",
            "allow_always",
        ),
        ("decline", "Reject", "reject_once"),
    ]
    .into_iter()
    .map(|(id, name, kind)| ApprovalOption {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
    })
    .collect()
}
