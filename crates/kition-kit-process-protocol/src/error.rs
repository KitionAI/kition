// Copied from kition-sdk crates/kition-kit-process-protocol/src/error.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! JSON-RPC errors and the kit-specific `data.reason` codes (protocol section 10).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stable machine-readable reason carried in `error.data.reason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorReason {
    Unauthorized,
    NotInitialized,
    RoleForbidden,
    UnsupportedProtocol,
    DocumentNotFound,
    DocumentDirty,
    UnsupportedFormat,
    IoError,
    FileNotGranted,
    FileConflict,
    FileAlreadyCommitted,
    FileUnsavedEdits,
    FileNotAllowed,
    FileQuota,
    CommandNotFound,
    CommandDisabled,
    InvalidParams,
    /// A file the kit asked for by path that passes every check of the host's confinement and does
    /// not exist (section 10). A path that fails a check is `FileNotAllowed`, whether it exists
    /// or not.
    FileNotFound,
    RequestCancelled,
}

impl ErrorReason {
    pub const ALL: [Self; 19] = [
        Self::Unauthorized,
        Self::NotInitialized,
        Self::RoleForbidden,
        Self::UnsupportedProtocol,
        Self::DocumentNotFound,
        Self::DocumentDirty,
        Self::UnsupportedFormat,
        Self::IoError,
        Self::FileNotGranted,
        Self::FileConflict,
        Self::FileAlreadyCommitted,
        Self::FileUnsavedEdits,
        Self::FileNotAllowed,
        Self::FileQuota,
        Self::CommandNotFound,
        Self::CommandDisabled,
        Self::InvalidParams,
        Self::FileNotFound,
        Self::RequestCancelled,
    ];

    /// The JSON-RPC error code paired with this reason.
    pub const fn code(self) -> i64 {
        match self {
            Self::Unauthorized => -32001,
            Self::NotInitialized => -32002,
            Self::RoleForbidden => -32003,
            Self::UnsupportedProtocol => -32004,
            Self::DocumentNotFound => -32010,
            Self::DocumentDirty => -32011,
            Self::UnsupportedFormat => -32012,
            Self::IoError => -32013,
            Self::FileNotGranted => -32014,
            Self::FileConflict => -32015,
            Self::FileAlreadyCommitted => -32016,
            Self::FileUnsavedEdits => -32017,
            Self::FileNotAllowed => -32018,
            Self::FileQuota => -32019,
            Self::CommandNotFound => -32020,
            Self::CommandDisabled => -32021,
            Self::InvalidParams => -32022,
            Self::FileNotFound => -32023,
            Self::RequestCancelled => -32800,
        }
    }

    pub fn from_code(code: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.code() == code)
    }

    const fn message(self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::NotInitialized => "not initialized",
            Self::RoleForbidden => "method not allowed for this role",
            Self::UnsupportedProtocol => "unsupported protocol version",
            Self::DocumentNotFound => "document not found",
            Self::DocumentDirty => "document has unsaved changes",
            Self::UnsupportedFormat => "unsupported format",
            Self::IoError => "read or write failed",
            Self::FileNotGranted => "file not granted",
            Self::FileConflict => "the file changed since it was read",
            Self::FileAlreadyCommitted => "the file was already committed",
            Self::FileUnsavedEdits => "the file is open with unsaved edits",
            Self::FileNotAllowed => "the host does not allow this file",
            Self::FileQuota => "the host's write cap was reached",
            Self::CommandNotFound => "command not found",
            Self::CommandDisabled => "command disabled",
            Self::InvalidParams => "invalid command parameters",
            Self::FileNotFound => "no such file",
            Self::RequestCancelled => "request cancelled",
        }
    }
}

/// The `error.data` object of a kit error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ErrorData {
    pub reason: ErrorReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// `invalid_params`: one entry per wrong parameter, each an object `{ path, message,
    /// expected? }` ([`InvalidParam`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<Value>>,
}

/// One entry of an `invalid_params` error's `data.errors` (section 10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidParam {
    /// A JSON Pointer into the command's params: `/type`, `/fields/0/type`.
    pub path: String,
    pub message: String,
    /// What the command takes there, in words: `one of "text", "number", …`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
}

/// A JSON-RPC 2.0 error object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message} ({code})")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;

    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: None }
    }

    pub fn parse_error() -> Self {
        Self::new(Self::PARSE_ERROR, "parse error")
    }

    pub fn invalid_request(detail: impl Into<String>) -> Self {
        Self::new(Self::INVALID_REQUEST, detail)
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(Self::METHOD_NOT_FOUND, format!("method not found: {method}"))
    }

    pub fn invalid_params(detail: impl Into<String>) -> Self {
        Self::new(Self::INVALID_PARAMS, detail)
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(Self::INTERNAL_ERROR, detail)
    }

    /// A kit error with its paired code and `data.reason`.
    pub fn kit(reason: ErrorReason) -> Self {
        Self::kit_data(ErrorData { reason, detail: None, errors: None })
    }

    /// A kit error with a sanitized `data.detail`.
    pub fn kit_detail(reason: ErrorReason, detail: impl Into<String>) -> Self {
        Self::kit_data(ErrorData { reason, detail: Some(detail.into()), errors: None })
    }

    pub fn kit_data(data: ErrorData) -> Self {
        let reason = data.reason;
        Self { code: reason.code(), message: reason.message().to_owned(), data: serde_json::to_value(data).ok() }
    }

    /// The kit reason, when `data.reason` is present and recognized.
    pub fn reason(&self) -> Option<ErrorReason> {
        let reason = self.data.as_ref()?.get("reason")?;
        serde_json::from_value(reason.clone()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for reason in ErrorReason::ALL {
            assert_eq!(ErrorReason::from_code(reason.code()), Some(reason));
            let error = RpcError::kit(reason);
            assert_eq!(error.code, reason.code());
            assert_eq!(error.reason(), Some(reason));
        }
        assert_eq!(ErrorReason::from_code(-32603), None);
        assert_eq!(ErrorReason::from_code(-32023), Some(ErrorReason::FileNotFound));
    }

    /// A reason added after a receiver was built (section 12) reaches it as an error without a
    /// reason it knows, which it handles as it handles any failed request.
    #[test]
    fn a_reason_the_receiver_does_not_know_is_no_reason() {
        let later: RpcError =
            serde_json::from_value(serde_json::json!({ "code": -32099, "message": "later", "data": { "reason": "some_later_reason" } }))
                .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(later.reason(), None);
        assert_eq!(ErrorReason::from_code(later.code), None);
    }

    #[test]
    fn detail_is_serialized_under_data() {
        let error = RpcError::kit_detail(ErrorReason::IoError, "disk full");
        let value = serde_json::to_value(&error).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(value["data"]["reason"], "io_error");
        assert_eq!(value["data"]["detail"], "disk full");
        assert_eq!(value["code"], -32013);
    }
}
