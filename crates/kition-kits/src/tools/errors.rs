// Copied from kition-sdk crates/kition-kits/src/tools/errors.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Structured error codes in kit tool results (architecture section 13): every failure carries
//! `{ code, message, index?, retryable? }`, so a model can recover without parsing prose. The
//! object-model codes are `kition_kdm::batch::BatchErrorCode`'s; the others name what the Kit
//! Protocol reasons and the host's own checks say.

use kition_kdm::batch::BatchErrorCode;
use kition_kit_process_protocol::ErrorReason;
use serde_json::{Map, Value, json};

use crate::bridge::BridgeFailure;
use crate::manager::KitError;

/// Why a kit tool failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// An object-model failure: `invalid-op`, `not-found`, `invalid-value`, `read-only`, or
    /// `command-failed`, as `model/batch` answers them.
    Batch(BatchErrorCode),
    /// The arguments are wrong: a missing `path`, a file of another kit, an empty step list.
    InvalidParams,
    /// The call needs the file open in its kit editor (drafts live there), or the document is
    /// not open in the kit.
    NotOpen,
    /// The call needs the agent's draft, and there is none yet: edit with `draft: true` first.
    DraftRequired,
    /// No command has this id: search with `<prefix>_commands`.
    UnknownCommand,
    /// The host's configuration or the agent's role refuses this (a command, a path outside the
    /// workspace).
    NotAllowed,
    /// The kit does not offer this (no object model, no drafts in its editor).
    Unsupported,
    /// The kit is not installed, not running, or did not answer in time.
    Unavailable,
    Timeout,
    MemoryLimit,
    Cancelled,
    /// Others changed what the write acts on since its `basis`: nothing ran; look at
    /// `others` and `conflicts`, and decide again from the `revision` the refusal gives.
    Conflict,
    /// The file is encrypted, and this host was given no password for it, or one that does not open
    /// it. The message says where the person gives one: never in a call.
    PasswordRequired,
    PasswordIncorrect,
    /// Anything else.
    Failed,
}

impl ErrorCode {
    pub const READ_ONLY: Self = Self::Batch(BatchErrorCode::ReadOnly);
    pub const COMMAND_FAILED: Self = Self::Batch(BatchErrorCode::CommandFailed);
    pub const NOT_FOUND: Self = Self::Batch(BatchErrorCode::NotFound);

    /// Every code, as the tools answer them.
    pub const ALL: [Self; 19] = [
        Self::Batch(BatchErrorCode::InvalidOp),
        Self::Batch(BatchErrorCode::NotFound),
        Self::Batch(BatchErrorCode::InvalidValue),
        Self::Batch(BatchErrorCode::ReadOnly),
        Self::Batch(BatchErrorCode::CommandFailed),
        Self::InvalidParams,
        Self::NotOpen,
        Self::DraftRequired,
        Self::UnknownCommand,
        Self::NotAllowed,
        Self::Unsupported,
        Self::Unavailable,
        Self::Timeout,
        Self::MemoryLimit,
        Self::Cancelled,
        Self::Conflict,
        Self::PasswordRequired,
        Self::PasswordIncorrect,
        Self::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Batch(code) => code.as_str(),
            Self::InvalidParams => "invalid-params",
            Self::NotOpen => "not-open",
            Self::DraftRequired => "draft-required",
            Self::UnknownCommand => "unknown-command",
            Self::NotAllowed => "not-allowed",
            Self::Unsupported => "unsupported",
            Self::Unavailable => "unavailable",
            Self::Timeout => "timeout",
            Self::MemoryLimit => "memory-limit",
            Self::Cancelled => "cancelled",
            Self::Conflict => "conflict",
            Self::PasswordRequired => "password-required",
            Self::PasswordIncorrect => "password-incorrect",
            Self::Failed => "failed",
        }
    }

    /// A code as a kit or an editor spells it: these codes, and the Kit Process Protocol reasons
    /// (`command_not_found`, `document_not_found`, …).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().replace('_', "-");
        if let Some(code) = Self::ALL.into_iter().find(|code| code.as_str() == text) {
            return Some(code);
        }
        Some(match text.as_str() {
            "command-not-found" => Self::UnknownCommand,
            "document-not-found" => Self::NotOpen,
            "command-disabled" => Self::COMMAND_FAILED,
            "uri-not-granted" | "role-forbidden" | "forbidden" => Self::NotAllowed,
            "unsupported-format" | "surface-mechanism-unsupported" => Self::Unsupported,
            "stopped" | "request-cancelled" => Self::Unavailable,
            _ => return None,
        })
    }

    /// Whether the call may succeed later: the kit or the editor was only busy or restarting, or
    /// (a conflict) once made again on the revision the refusal gives.
    pub fn retryable(self) -> bool {
        matches!(self, Self::Unavailable | Self::Timeout | Self::Conflict)
    }
}

/// A tool's failure, with what had already happened when it stopped.
#[derive(Clone, Debug)]
pub struct KitToolError {
    pub code: ErrorCode,
    /// What happened, for the model and the person.
    pub message: String,
    /// The step or operation that failed, when one did.
    pub index: Option<usize>,
    /// The step of a kit request whose own error this is, when the kit named one (`data.step`:
    /// a step of a premise plan, of an editor's `ai/run`): that step failed, not the request
    /// around it. Not part of the tool's answer.
    pub step: Option<usize>,
    /// The kit answered `invalid_params` and named no wrong parameter (`data.errors`): what it
    /// answers for a command that ran and failed too (Kit Process Protocol section 10). For a
    /// step's error, [`Self::of_command`].
    pub(crate) unnamed: bool,
    pub retryable: bool,
    /// What the tool had done before it stopped (completed steps, the document).
    pub output: Option<Value>,
}

impl KitToolError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), index: None, step: None, unnamed: false, retryable: code.retryable(), output: None }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidParams, message)
    }

    /// This error as one of a command that was run: `command-failed` where the kit answered
    /// `invalid_params` and named no parameter ([`Self::unnamed`]; KHP A18), without the
    /// protocol's words for wrong parameters.
    #[must_use]
    pub(crate) fn of_command(mut self) -> Self {
        if self.unnamed {
            self.unnamed = false;
            self.code = ErrorCode::COMMAND_FAILED;
            if let Some(own) = self.message.strip_prefix("invalid command parameters: ") {
                self.message = own.to_owned();
            }
        }
        self
    }

    #[must_use]
    pub fn at(mut self, index: Option<usize>) -> Self {
        self.index = index;
        self
    }

    #[must_use]
    pub fn with_output(mut self, output: Value) -> Self {
        self.output = Some(output);
        self
    }

    /// The same failure with `context` before its message: `step 2 (`x`) failed: …`.
    #[must_use]
    pub fn context(mut self, context: &str) -> Self {
        self.message = format!("{context}{}", self.message);
        self
    }

    /// `{ code, message, index?, retryable? }`.
    pub fn to_json(&self) -> Value {
        let mut error = json!({ "code": self.code.as_str(), "message": self.message });
        if let Some(index) = self.index {
            error["index"] = json!(index);
        }
        if self.retryable {
            error["retryable"] = Value::Bool(true);
        }
        error
    }

    /// The tool's canonical failure output: what it had done (`output`), with `error`.
    pub fn structured(&self) -> Value {
        let mut out = match &self.output {
            Some(Value::Object(fields)) => fields.clone(),
            Some(other) => Map::from_iter([("output".to_owned(), other.clone())]),
            None => Map::new(),
        };
        out.insert("error".into(), self.to_json());
        Value::Object(out)
    }

    /// An editor's refusal over the Kit AI bridge, with the code its error data names (an
    /// object-model refusal's `code` and `index`, a refusal's `reason`) and the step it names
    /// (`step`).
    pub fn from_bridge(failure: BridgeFailure) -> Self {
        let data = failure.data.unwrap_or(Value::Null);
        let named = ["code", "reason"].into_iter().find_map(|key| data.get(key).and_then(Value::as_str)).and_then(ErrorCode::parse);
        let number = |key: &str| data.get(key).and_then(Value::as_u64).and_then(|value| usize::try_from(value).ok());
        let code = named.unwrap_or_else(|| guess(&failure.message));
        let error = Self::new(code, failure.message);
        // Made again, edits the window got and never answered may be made twice.
        let retryable = error.retryable && data["unanswered"] != true;
        Self { step: number("step"), retryable, ..error.at(number("index")) }
    }
}

/// The code of an editor failure that names none, from its message.
fn guess(message: &str) -> ErrorCode {
    let lower = message.to_lowercase();
    if lower.contains("no draft") {
        ErrorCode::DraftRequired
    } else if lower.contains("unknown command") || lower.contains("no such command") {
        ErrorCode::UnknownCommand
    } else if lower.contains("read-only") {
        ErrorCode::READ_ONLY
    } else if lower.contains("not open") || lower.contains("window closed") {
        ErrorCode::NotOpen
    } else if lower.contains("did not answer") {
        ErrorCode::Unavailable
    } else if lower.contains("failed") {
        ErrorCode::COMMAND_FAILED
    } else {
        ErrorCode::Failed
    }
}

impl From<KitError> for KitToolError {
    fn from(error: KitError) -> Self {
        // The read after a save failed: the read's failure, but the save happened, so it is not
        // to be retried as a whole.
        if let KitError::Saved(inner) = error {
            let message = format!("the document was saved to its file, but reading it after the save failed: {inner}");
            let failure = Self::from(*inner);
            return Self { message, retryable: false, ..failure };
        }
        let mut message = error.to_string();
        if let KitError::Kit { reason: Some(reason @ (ErrorReason::PasswordRequired | ErrorReason::PasswordIncorrect)), .. } = &error {
            let variable = crate::manager::PASSWORD_VARIABLE;
            message = if *reason == ErrorReason::PasswordRequired {
                format!(
                    "the file is encrypted and opens with its password. Ask the person to put it in the environment variable {variable} of the program that runs these tools and to start that program again, or, where the file can be open in an editor, to open it there with the password. Never ask for the password itself: no call takes one"
                )
            } else {
                format!(
                    "the file is encrypted, and the password this program was given does not open it. Ask the person to correct it in the environment variable {variable} and to start the program again. Never ask for the password itself: no call takes one"
                )
            };
        }
        let (code, index) = match &error {
            KitError::UnknownKit(_) | KitError::InvalidPath(_) => (ErrorCode::InvalidParams, None),
            KitError::NotAllowed(_) => (ErrorCode::NotAllowed, None),
            KitError::Timeout { .. } => (ErrorCode::Timeout, None),
            KitError::MemoryLimit { .. } => (ErrorCode::MemoryLimit, None),
            KitError::Cancelled => (ErrorCode::Cancelled, None),
            KitError::NotInstalled { .. }
            | KitError::NoWorkspace
            | KitError::Launch { .. }
            | KitError::VersionMismatch { .. }
            | KitError::Stopped { .. }
            | KitError::Unavailable(_) => (ErrorCode::Unavailable, None),
            KitError::Saved(_) => unreachable!("answered above"),
            KitError::Model { code, index, .. } => (ErrorCode::parse(code).unwrap_or(ErrorCode::Batch(BatchErrorCode::InvalidOp)), *index),
            KitError::Kit { reason, .. } => (
                match reason {
                    Some(ErrorReason::CommandNotFound) => ErrorCode::UnknownCommand,
                    Some(ErrorReason::CommandDisabled) => ErrorCode::COMMAND_FAILED,
                    Some(ErrorReason::DocumentNotFound) => ErrorCode::NotOpen,
                    Some(ErrorReason::InvalidParams | ErrorReason::TemplateInvalid) => ErrorCode::InvalidParams,
                    Some(ErrorReason::FileNotGranted | ErrorReason::FileNotAllowed | ErrorReason::RoleForbidden) => ErrorCode::NotAllowed,
                    Some(ErrorReason::UnsupportedFormat | ErrorReason::TemplateUnsupported) => ErrorCode::Unsupported,
                    Some(ErrorReason::PasswordRequired) => ErrorCode::PasswordRequired,
                    Some(ErrorReason::PasswordIncorrect) => ErrorCode::PasswordIncorrect,
                    Some(ErrorReason::RequestCancelled) => ErrorCode::Unavailable,
                    Some(_) | None => ErrorCode::Failed,
                },
                None,
            ),
        };
        let step = match &error {
            KitError::Kit { step, .. } | KitError::Model { step, .. } => *step,
            _ => None,
        };
        let unnamed = matches!(&error, KitError::Kit { reason: Some(ErrorReason::InvalidParams), errors, .. } if errors.is_empty());
        let mut failure = Self { step, unnamed, ..Self::new(code, message).at(index) };
        // A stopped kit restarts on the next call.
        failure.retryable |= matches!(error, KitError::Stopped { .. });
        failure
    }
}

impl From<BridgeFailure> for KitToolError {
    fn from(failure: BridgeFailure) -> Self {
        Self::from_bridge(failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_failures_keep_their_types() {
        assert_eq!(KitToolError::from(KitError::Timeout { name: "Test", method: "file.open".into() }).to_json()["code"], "timeout");
        let memory = KitToolError::from(KitError::MemoryLimit { name: "Test" });
        assert_eq!(memory.to_json()["code"], "memory-limit");
        assert!(!memory.retryable, "blindly retrying an oversized document is not a remedy");
        assert_eq!(KitToolError::from(KitError::Cancelled).to_json()["code"], "cancelled");
    }

    #[test]
    fn a_path_the_call_may_not_name_is_not_allowed() {
        let refused = KitToolError::from(KitError::NotAllowed("`../a.kvector` is outside the workspace".into()));
        assert_eq!(refused.code, ErrorCode::NotAllowed, "KHP A29 answers not-allowed (A18)");
        assert_eq!(ErrorCode::NotAllowed.as_str(), "not-allowed");
    }

    #[test]
    fn every_code_spells_and_parses_back() {
        for code in ErrorCode::ALL {
            assert_eq!(ErrorCode::parse(code.as_str()), Some(code), "{}", code.as_str());
        }
        assert_eq!(ErrorCode::READ_ONLY.as_str(), "read-only");
        assert_eq!(ErrorCode::parse("command_not_found"), Some(ErrorCode::UnknownCommand));
        assert_eq!(ErrorCode::parse("document_not_found"), Some(ErrorCode::NotOpen));
        assert_eq!(ErrorCode::parse("no-such-code"), None);
    }

    #[test]
    fn failures_answer_a_code_a_message_and_what_was_done() {
        let failed =
            KitToolError::new(ErrorCode::COMMAND_FAILED, "step 1 failed").at(Some(1)).with_output(json!({ "completed": [{ "command": "a" }] }));
        assert_eq!(
            failed.structured(),
            json!({
                "completed": [{ "command": "a" }],
                "error": { "code": "command-failed", "message": "step 1 failed", "index": 1 },
            })
        );
        let busy = KitToolError::from(KitError::Stopped { name: "Vector" });
        assert_eq!(busy.code, ErrorCode::Unavailable);
        assert_eq!(busy.to_json()["retryable"], true);
        let unknown = KitToolError::from(KitError::Kit {
            reason: Some(ErrorReason::CommandNotFound),
            message: "no command `x`".into(),
            errors: Vec::new(),
            step: None,
        });
        assert_eq!(unknown.to_json()["code"], "unknown-command");
        let model =
            KitToolError::from(KitError::Model { code: "read-only".into(), index: None, message: "the document is read-only".into(), step: None });
        assert_eq!(model.code, ErrorCode::READ_ONLY);
    }

    /// A kit names the step of its request whose own error it answers (`data.step`), over the
    /// Kit Process Protocol and over the editor's bridge alike; an error that names none has none.
    #[test]
    fn a_step_the_kit_names_is_kept() {
        let headless = KitToolError::from(KitError::Kit {
            reason: Some(ErrorReason::InvalidParams),
            message: "invalid command parameters: `shade` is one of `light`, `dark`".into(),
            errors: Vec::new(),
            step: Some(0),
        });
        assert_eq!((headless.code, headless.step, headless.index), (ErrorCode::InvalidParams, Some(0), None));
        assert!(!headless.to_json().as_object().is_some_and(|error| error.contains_key("step")), "the tool's answer gives `index`, not `step`");
        let model = KitToolError::from(KitError::Model { code: "not-found".into(), index: Some(0), message: "no `x`".into(), step: Some(2) });
        assert_eq!((model.code, model.index, model.step), (ErrorCode::NOT_FOUND, Some(0), Some(2)));
        let editor = KitToolError::from_bridge(BridgeFailure {
            message: "step 0 (`shape.shade`) failed: `shade` is one of `light`, `dark`".into(),
            data: Some(json!({ "reason": "invalid-params", "command": "shape.shade", "step": 0 })),
        });
        assert_eq!((editor.code, editor.step), (ErrorCode::InvalidParams, Some(0)));
        let planning = KitToolError::from(KitError::Kit { reason: None, message: "premise plan unavailable".into(), errors: Vec::new(), step: None });
        assert_eq!(planning.step, None);
        assert_eq!(KitToolError::from_bridge("premise plan limit".into()).step, None);
    }

    #[test]
    fn editor_refusals_keep_their_codes() {
        let refused = KitToolError::from_bridge(BridgeFailure {
            message: "op 2 failed".into(),
            data: Some(json!({ "code": "not-found", "index": 2, "message": "op 2 failed" })),
        });
        assert_eq!((refused.code, refused.index), (ErrorCode::NOT_FOUND, Some(2)));
        let denied = KitToolError::from_bridge(BridgeFailure {
            message: "`file.export` is not allowed here".into(),
            data: Some(json!({ "reason": "not-allowed" })),
        });
        assert_eq!(denied.code, ErrorCode::NotAllowed);
        let plain = KitToolError::from_bridge("step 0 (`no.such`) failed: unknown command".into());
        assert_eq!(plain.code, ErrorCode::UnknownCommand);
        let undrafted = KitToolError::from_bridge("there is no draft of this document: run the agent with `draft: true` first".into());
        assert_eq!(undrafted.code, ErrorCode::DraftRequired);
        let late = KitToolError::from_bridge(BridgeFailure {
            message: "the editor did not answer `kit/call` in time".into(),
            data: Some(json!({ "reason": "timeout" })),
        });
        assert!(late.retryable);
    }
}
