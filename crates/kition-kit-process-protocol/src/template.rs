// Copied from kition-sdk crates/kition-kit-process-protocol/src/template.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `KitTemplates 1.0`: a template is a document, and a new document from a template is an
//! instance of it. Two shapes live here, shared by both sides:
//!
//! - the Kit Process Protocol request `template.instantiate` ([`TemplateInstantiateParams`],
//!   [`TemplateInstantiateResult`]; feature [`TEMPLATE_FEATURE`]), which the SDK composes from a
//!   fork, the kit's format step and the attachments (TI1 to TI6);
//! - the engine contract member `instantiate_format(bytes, format, params)` (WebAssembly
//!   `instantiateFormat`), the one step that needs the kit's knowledge of its formats
//!   ([`InstantiateFormatParams`] in, [`InstantiatedFormat`] out).
//!
//! The rules (`KitTemplates 1.0`):
//!
//! - **TP1** A template is the integrator's file; Kition keeps no template library.
//! - **TP2** Any document can be a template; a standard template format (`.dotx`) is read as one.
//! - **TP3** An instance is always a new document: no history, a new KDM internal id in a file that
//!   carries one, and its file identity (`fileId`) is the host's, given when it is stored. No result
//!   reports an id.
//! - **TP4** The instance owns its attachments: every `kition-asset:` it refers to is copied to the
//!   storage the instance lives in.
//! - **TP5** A kit does only what depends on its format (TF2, engine rule E23); the SDK does the
//!   rest once.
//! - **TF1** A manifest format with `instantiatesAs` is a template format (platform K27); **TF2**
//!   the format function; **TF3** losses are reported in `lossy`; **TF4** one function for the page
//!   and headless.
//! - **TI1** A new internal id (`file.fork`'s step); **TI2** the document format; **TI3** the
//!   attachments (TA1 to TA9); **TI4** nothing of the template's past: no history, created and
//!   modified times now, the revision started again where the format has them; **TI5** `properties`
//!   and `comments`; **TI6** one commit to the `create` handle `target`, nothing written when any
//!   step fails.

use kition_kdm::asset::AssetRef;
use serde::{Deserialize, Serialize};

/// The feature a kit lists in `capabilities.features` (and its manifest's `headless.features`)
/// when it answers `template.instantiate`. A kit lists it only beside `file.identity`, since the
/// first step of an instance is the fork (TI1).
pub const TEMPLATE_FEATURE: &str = "template.instantiate";

/// What becomes of the comments a template holds (TI5): left out of the instance (`drop`, the
/// default: a template author's notes are not every contract's), or kept (`keep`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateComments {
    #[default]
    Drop,
    Keep,
}

impl TemplateComments {
    pub fn is_drop(&self) -> bool {
        *self == Self::Drop
    }
}

/// The document properties an instance may be given (TI5), and those it was given: each only for
/// a format that holds it. The author is a name only, since a file has no place for a person's id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateProperties {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl TemplateProperties {
    pub fn is_empty(&self) -> bool {
        self.author.is_none() && self.title.is_none()
    }
}

/// What a conversion could not keep (TI2): never silent. `code` is a stable code the kit documents
/// (for example `macros_dropped`), `detail` says it to a person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lossy {
    pub code: String,
    pub detail: String,
}

/// What the engine contract member `instantiate_format` is given beside the template's bytes and
/// format id (TI2, TI4, TI5). As JSON it is the WebAssembly `instantiateFormat`'s third argument.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantiateFormatParams {
    /// The format the instance is written in: the `id` the manifest's `instantiatesAs` names for
    /// the template's format, or `None` when that format is no template format (the instance keeps
    /// its format).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instantiates_as: Option<String>,
    /// Now, ISO 8601 UTC to the second (`2026-12-19T09:30:00Z`): the instance's created and
    /// modified time where its format keeps them (TI4).
    pub now: String,
    /// The properties to write, where the format holds them (TI5).
    #[serde(default, skip_serializing_if = "TemplateProperties::is_empty")]
    pub properties: TemplateProperties,
    /// What becomes of the comments the file holds (TI5). The SDK handles a package's
    /// `comments.json` itself.
    #[serde(default)]
    pub comments: TemplateComments,
}

/// What `instantiate_format` answers: the instance's bytes and the format they are in (the
/// `instantiatesAs` it was given, or the template's own format), what the conversion could not
/// keep, and the properties it wrote. As JSON (without `bytes`) it is the report of the
/// WebAssembly `instantiateFormat`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstantiatedFormat {
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub format: String,
    #[serde(default)]
    pub lossy: Vec<Lossy>,
    #[serde(default, skip_serializing_if = "TemplateProperties::is_empty")]
    pub properties: TemplateProperties,
}

impl InstantiatedFormat {
    /// The template's bytes as they are, in their own format: what a kit answers for a format that
    /// is no template format and keeps no times, revision, comments or properties (the default of
    /// the engine contract member).
    pub fn unchanged(bytes: &[u8], format: &str) -> Self {
        Self { bytes: bytes.to_vec(), format: format.to_owned(), lossy: Vec::new(), properties: TemplateProperties::default() }
    }
}

/// `template.instantiate`: a new document from the template `file` (a `read` handle on a
/// document of the kit, or a `kition-package/1` or `/2` holding one), written to the `create`
/// handle `target`, which it never replaces (H5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateInstantiateParams {
    pub file: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<TemplateProperties>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<TemplateComments>,
    /// A `read` handle on a package whose `objects/` give attachment bytes beside the template's
    /// own (kit-assets 9.5); nothing else of it is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<String>,
}

/// The attachments of an instance (TI3): those written with it, and those neither the template
/// nor `assets` had, which never fail the call (the instance shows a placeholder).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateAssets {
    pub copied: Vec<AssetRef>,
    pub missing: Vec<AssetRef>,
}

/// What `template.instantiate` wrote: the target's display name and the version its commit
/// answered, the format's `id`, what the conversion could not keep, the attachments, and the
/// properties written (omitted when none was). No id: the new document's `fileId` is the host's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateInstantiateResult {
    pub name: String,
    pub version: String,
    pub format: String,
    pub lossy: Vec<Lossy>,
    pub assets: TemplateAssets,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<TemplateProperties>,
}

/// Why `instantiate_format` wrote nothing, with the reason the caller is told (engine rule E23):
/// a template whose format the engine cannot write is `template_unsupported` (-32050), bytes it
/// cannot read are `template_invalid` (-32051). A plain `String` (`?` on a `Result<_, String>`,
/// `.into()`) is [`TemplateError::Invalid`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateError {
    /// The engine cannot write this template's format: `template_unsupported`.
    Unsupported(String),
    /// The engine cannot read these bytes: `template_invalid`.
    Invalid(String),
}

impl TemplateError {
    pub fn unsupported(detail: impl Into<String>) -> Self {
        Self::Unsupported(detail.into())
    }

    pub fn invalid(detail: impl Into<String>) -> Self {
        Self::Invalid(detail.into())
    }

    /// The protocol reason the caller is told.
    pub const fn reason(&self) -> crate::ErrorReason {
        match self {
            Self::Unsupported(_) => crate::ErrorReason::TemplateUnsupported,
            Self::Invalid(_) => crate::ErrorReason::TemplateInvalid,
        }
    }

    /// The engine's sentence for a person.
    pub fn detail(&self) -> &str {
        match self {
            Self::Unsupported(detail) | Self::Invalid(detail) => detail,
        }
    }
}

impl From<String> for TemplateError {
    fn from(detail: String) -> Self {
        Self::Invalid(detail)
    }
}

impl From<&str> for TemplateError {
    fn from(detail: &str) -> Self {
        Self::Invalid(detail.to_owned())
    }
}

impl std::fmt::Display for TemplateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.detail())
    }
}

impl std::error::Error for TemplateError {}

impl From<TemplateError> for crate::RpcError {
    fn from(error: TemplateError) -> Self {
        Self::kit_detail(error.reason(), error.detail())
    }
}
