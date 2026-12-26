// Copied from kition-sdk crates/kition-kit-process-protocol/src/methods.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Typed method descriptors: each request and notification names its wire
//! method and its parameter and result types.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::template::*;
use crate::types::*;

/// A request method.
pub trait RequestMethod {
    const NAME: &'static str;
    type Params: Serialize + DeserializeOwned + Send + Sync;
    type Result: Serialize + DeserializeOwned + Send;
}

/// A request the kit sends to the host on the host connection (section 5.1).
pub trait HostServiceMethod {
    const NAME: &'static str;
    type Params: Serialize + DeserializeOwned + Send + Sync;
    type Result: Serialize + DeserializeOwned + Send;
}

/// A notification method.
pub trait NotificationMethod {
    const NAME: &'static str;
    type Params: Serialize + DeserializeOwned + Send + Sync;
}

macro_rules! requests {
    ($($(#[$doc:meta])* $ty:ident = $name:literal ($params:ty) -> $result:ty;)*) => {
        $(
            $(#[$doc])*
            pub enum $ty {}
            impl RequestMethod for $ty {
                const NAME: &'static str = $name;
                type Params = $params;
                type Result = $result;
            }
        )*
        /// Every request method name.
        pub const REQUESTS: &[&str] = &[$($name),*];
    };
}

macro_rules! notifications {
    ($($(#[$doc:meta])* $ty:ident = $name:literal ($params:ty);)*) => {
        $(
            $(#[$doc])*
            pub enum $ty {}
            impl NotificationMethod for $ty {
                const NAME: &'static str = $name;
                type Params = $params;
            }
        )*
        /// Every notification method name.
        pub const NOTIFICATIONS: &[&str] = &[$($name),*];
    };
}

requests! {
    Initialize = "kit.initialize" (InitializeParams) -> InitializeResult;
    Ping = "kit.ping" (Empty) -> Empty;
    SetPreferences = "kit.setPreferences" (SetPreferencesParams) -> Empty;
    Shutdown = "kit.shutdown" (Empty) -> Empty;
    DocumentOpen = "file.open" (DocumentOpenParams) -> DocumentState;
    DocumentList = "file.list" (Empty) -> DocumentListResult;
    DocumentActivate = "file.activate" (DocumentRef) -> Empty;
    DocumentSave = "file.save" (DocumentRef) -> DocumentWritten;
    DocumentSaveAs = "file.saveAs" (DocumentSaveAsParams) -> DocumentWritten;
    DocumentExport = "file.export" (DocumentExportParams) -> DocumentWritten;
    /// Host, optional: a kit with the feature `file.takeOutput` (section 5.7).
    DocumentTakeOutput = "file.takeOutput" (DocumentTakeOutputParams) -> DocumentTakeOutputResult;
    DocumentClose = "file.close" (DocumentCloseParams) -> Empty;
    /// Optional: a kit with the feature `file.identity` (section 5.6).
    DocumentIdentity = "file.identity" (DocumentIdentityParams) -> DocumentIdentityResult;
    /// Optional: a kit with the feature `file.identity` (section 5.6).
    DocumentFork = "file.fork" (DocumentForkParams) -> DocumentForkResult;
    /// Optional: a kit with the feature `template.instantiate` (`KitTemplates 1.0`).
    TemplateInstantiate = "template.instantiate" (TemplateInstantiateParams) -> TemplateInstantiateResult;
    /// Host: reads the document's file again, dropping its unsaved edits (a conflict, section 5).
    DocumentReload = "file.reload" (DocumentRef) -> DocumentState;
    CommandsList = "command.list" (CommandsListParams) -> CommandsListResult;
    CommandsExecute = "command.execute" (CommandsExecuteParams) -> CommandsExecuteResult;
    ViewScreenshot = "view.screenshot" (ViewScreenshotParams) -> Image;
    ViewDescribe = "view.describe" (DocumentRef) -> ViewDescribeResult;
    /// Optional: a kit with the capability `document-text` (`KitText 1.0`).
    DocumentText = "file.text" (DocumentTextParams) -> DocumentTextResult;
}

macro_rules! host_services {
    ($($(#[$doc:meta])* $ty:ident = $name:literal ($params:ty) -> $result:ty;)*) => {
        $(
            $(#[$doc])*
            pub enum $ty {}
            impl HostServiceMethod for $ty {
                const NAME: &'static str = $name;
                type Params = $params;
                type Result = $result;
            }
        )*
        /// Every request method a kit sends to its host.
        pub const HOST_SERVICES: &[&str] = &[$($name),*];
    };
}

host_services! {
    /// Basis-scoped immutable blob bytes, available only during a guarded call.
    HistoryBlobRead = "history.readBlob" (HistoryBlobReadParams) -> serde_json::Value;
    FilesStat = "storage.stat" (FileRef) -> FileStat;
    FilesRead = "storage.read" (FilesReadParams) -> FilesReadResult;
    /// A folder handle's files.
    FilesList = "storage.list" (FileRef) -> FilesListResult;
    FilesWrite = "storage.write" (FilesWriteParams) -> FilesWriteResult;
    FilesCreate = "storage.new" (FilesCreateParams) -> FileStat;
    FilesResolve = "storage.resolve" (FilesResolveParams) -> FileStat;
    FilesRelease = "storage.release" (FilesReleaseParams) -> Empty;
    /// Optional: a host that lists `fonts` (section 5.1a).
    FontsList = "fonts.list" (Empty) -> FontsListResult;
    /// Optional: a host that lists `fonts` (section 5.1a).
    FontsMatch = "fonts.match" (FontsMatchParams) -> FontsMatchResult;
    /// Optional: a host that lists `fonts` (section 5.1a).
    FontsRead = "fonts.read" (FontsReadParams) -> FontsReadResult;
    /// Optional: a host that lists `resources` (section 5.1b).
    ResourcesFetch = "resources.fetch" (ResourcesFetchParams) -> ResourcesFetchResult;
}

notifications! {
    /// Client to kit, once after a successful `kit.initialize`.
    Initialized = "kit.initialized" (Empty);
    /// Client to kit.
    CancelRequest = "$/cancelRequest" (CancelRequestParams);
    /// Host to kit.
    DocumentDidChangeOnDisk = "file.didChangeOnDisk" (DocumentRef);
    /// Kit to all clients.
    DocumentDidChangeState = "file.didChangeState" (DocumentState);
    /// Kit to all clients.
    DocumentDidSave = "file.didSave" (DocumentDidSaveParams);
    /// Kit to all clients.
    CommandsDidChangeEnabled = "command.didChangeEnabled" (CommandsDidChangeEnabledParams);
    /// Kit to all clients.
    Progress = "kit.progress" (ProgressParams);
    /// Kit to the client that asked, on a connection with the feature `answer.parts` (section 4):
    /// the next part of an answer longer than a message.
    AnswerPart = "kit.answerPart" (AnswerPartParams);
    /// Kit to all clients.
    Log = "kit.log" (LogParams);
    /// Host to kit: the handles expired or were revoked.
    FilesRevoked = "storage.revoked" (FilesReleaseParams);
}

/// Whether only the `host` role may send this method (protocol section 1).
pub fn is_host_only(method: &str) -> bool {
    matches!(method, "kit.shutdown" | "kit.setPreferences" | "file.activate" | "file.didChangeOnDisk" | "file.reload" | "file.takeOutput")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_only_methods() {
        for method in ["kit.shutdown", "kit.setPreferences", "file.activate"] {
            assert!(is_host_only(method), "{method}");
        }
        for method in ["kit.ping", "file.open", "command.execute", "view.screenshot"] {
            assert!(!is_host_only(method), "{method}");
        }
    }

    #[test]
    fn method_names_are_unique() {
        let mut names: Vec<_> = REQUESTS.iter().chain(NOTIFICATIONS).chain(HOST_SERVICES).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
    }
}
