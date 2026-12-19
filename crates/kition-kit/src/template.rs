// Copied from kition-sdk crates/kition-kit/src/template.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `KitTemplates 1.0` on the engine's side: the one step of making a document from a template that
//! depends on the file format, [`KitDocument::instantiate_format`](crate::KitDocument::instantiate_format)
//! (engine rule E23, TF2), exported to WebAssembly as the static `instantiateFormat` by
//! [`export_kit_document!`](crate::export_kit_document) (manifest rule K3b). The SDK runs it in a
//! page and headless alike (TF4), between the fork (TI1) and the attachments (TI3).
//!
//! A kit with template formats (manifest formats with `instantiatesAs`, K27) writes the document
//! format there; a kit whose formats keep created and modified times, a revision, comments or
//! document properties applies the parts of TI4 and TI5 that [`InstantiateFormatParams`] carries.
//! A kit whose files embed the document's KDM state, and so may hold comment threads, with no
//! template format and no times, revision or properties, answers with
//! `session::instantiate_embedded` (feature `session`): the comments dropped unless kept. Only a
//! kit whose files hold none of these needs nothing: the default answers the bytes it was given
//! ([`InstantiatedFormat::unchanged`]), which fails TI5 on a template that holds comments.
//!
//! ```ignore
//! fn instantiate_format(bytes: &[u8], format: &str, params: &InstantiateFormatParams) -> Result<InstantiatedFormat, TemplateError> {
//!     match (format, params.instantiates_as.as_deref()) {
//!         ("dotx", Some("docx")) => convert_template(bytes, params), // a `String` error is `Invalid`
//!         ("dotm", Some(_)) => Err(TemplateError::unsupported("this kit writes no macro-enabled documents")),
//!         _ => Ok(InstantiatedFormat::unchanged(bytes, format)),
//!     }
//! }
//! ```

pub use kition_kit_process_protocol::template::{
    InstantiateFormatParams, InstantiatedFormat, Lossy, TemplateComments, TemplateError, TemplateProperties,
};
use kition_kit_process_protocol::{ErrorReason, RpcError};

/// Why the WebAssembly `instantiateFormat` threw. The thrown `Error` carries `reason` and `code`
/// beside its message, so a page tells the caller what a headless kit would answer:
///
/// | `reason` | `code` | When |
/// | --- | --- | --- |
/// | `template_unsupported` | -32050 | the engine cannot write the template's format ([`TemplateError::Unsupported`]) |
/// | `template_invalid` | -32051 | the engine cannot read the bytes ([`TemplateError::Invalid`]) |
/// | `invalid_params` | -32602 | `params` is not the JSON of [`InstantiateFormatParams`] (the caller's mistake) |
/// | `internal_error` | -32603 | the engine answered another format than the one asked for (the kit's mistake) |
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstantiateFailure {
    pub reason: &'static str,
    pub code: i64,
    pub message: String,
}

impl InstantiateFailure {
    fn engine(error: TemplateError) -> Self {
        let (reason, code) = match error.reason() {
            ErrorReason::TemplateUnsupported => ("template_unsupported", ErrorReason::TemplateUnsupported.code()),
            _ => ("template_invalid", ErrorReason::TemplateInvalid.code()),
        };
        Self { reason, code, message: format!("instantiateFormat: {error}") }
    }
}

impl std::fmt::Display for InstantiateFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for InstantiateFailure {}

/// The message of the error a caller reports when a kit's engine answered `written` where
/// `expected` was asked for: the kit's mistake, never the template's (an internal error).
pub fn wrong_format_message(written: &str, expected: &str) -> String {
    format!("instantiateFormat: the kit's engine answered the format {written:?}, not {expected:?}, which it was asked for")
}

/// The WebAssembly `instantiateFormat` of a kit's document type: `params` as JSON in, the report
/// (`{format, lossy, properties?}`, [`InstantiatedFormat`] without its bytes) as JSON and the bytes
/// out. A format that is not the one `instantiatesAs` names, or not the template's own, is refused
/// here as the kit's mistake (`internal_error`), so a page never takes it for a document.
pub fn instantiate_json<D: crate::KitDocument>(bytes: &[u8], format: &str, params: &str) -> Result<(Vec<u8>, String), InstantiateFailure> {
    let params: InstantiateFormatParams = serde_json::from_str(params).map_err(|error| InstantiateFailure {
        reason: "invalid_params",
        code: RpcError::INVALID_PARAMS,
        message: format!("instantiateFormat: the params do not read: {error}"),
    })?;
    let mut instantiated = D::instantiate_format(bytes, format, &params).map_err(InstantiateFailure::engine)?;
    let expected = params.instantiates_as.as_deref().unwrap_or(format);
    if instantiated.format != expected {
        return Err(InstantiateFailure {
            reason: "internal_error",
            code: RpcError::INTERNAL_ERROR,
            message: wrong_format_message(&instantiated.format, expected),
        });
    }
    let bytes = std::mem::take(&mut instantiated.bytes);
    let report = serde_json::to_string(&instantiated).map_err(|error| InstantiateFailure {
        reason: "internal_error",
        code: RpcError::INTERNAL_ERROR,
        message: error.to_string(),
    })?;
    Ok((bytes, report))
}
