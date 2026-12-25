// Copied from kition-sdk crates/kition-kit-host/src/resources.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The host's `resources` service (Kit Process Protocol section 5.1b): the files a kit's
//! `resources.lock.json` lists and that are not on the machine yet. The kit reads those that are in
//! the folder [`RESOURCES_VARIABLE`] names, read-only; for one that is not it asks the host, which
//! answers at once that it is on its way, and asks again a little later. A kit never downloads.

use std::path::Path;
use std::sync::Arc;

use kition_kit_process_protocol::types::{ResourceFile, ResourceStatus, ResourcesFetchParams, ResourcesFetchResult};
use kition_kit_process_protocol::{HOST_SERVICE_RESOURCES, RpcError};
use kition_resources::{Fetches, Lock, State};
use serde_json::Value;

use crate::kit_files::HostService;
use crate::process::LaunchOptions;

/// The variable that names the folder of the machine's resources to a kit process.
pub const RESOURCES_VARIABLE: &str = "KITION_KIT_RESOURCES";

/// The resources one kit may ask for, and where the machine keeps them.
#[derive(Clone)]
pub struct KitResources {
    lock: Arc<Lock>,
    fetches: Fetches,
}

impl KitResources {
    #[must_use]
    pub fn new(lock: Lock, fetches: Fetches) -> Self {
        Self { lock: Arc::new(lock), fetches }
    }

    /// What the kit whose executable is `binary` may ask for, by the lock in its package; `None` for a
    /// package without one.
    pub fn of(binary: &Path, fetches: &Fetches) -> Result<Option<Self>, String> {
        let lock = binary.parent().map_or(Ok(None), Lock::beside)?;
        Ok(lock.map(|lock| Self::new(lock, fetches.clone())))
    }

    /// Lets the kit process started with `options` read the folder: named to it, and open to it in
    /// its sandbox, which needs it to be there.
    pub(crate) fn open_to(&self, options: &mut LaunchOptions) {
        let folder = self.fetches.folder().root();
        // One that cannot be made is said when the first file is to be written.
        let _ = std::fs::create_dir_all(folder);
        options.env.push((RESOURCES_VARIABLE.into(), folder.as_os_str().to_owned()));
        if let Some(sandbox) = &mut options.sandbox {
            sandbox.reads.push(folder.to_path_buf());
        }
    }

    fn fetch(&self, path: String) -> ResourceFile {
        let state = self.lock.file(&path).map_or(State::Unlisted, |file| self.fetches.ask(&self.lock, file));
        let (status, detail) = match state {
            State::Here => (ResourceStatus::Here, None),
            State::Coming => (ResourceStatus::Coming, None),
            State::Unavailable(why) => (ResourceStatus::Unavailable, Some(why)),
            State::Unlisted => (ResourceStatus::Unlisted, None),
        };
        ResourceFile { path, status, detail }
    }
}

impl std::fmt::Debug for KitResources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KitResources({} files, {})", self.lock.files.len(), self.fetches.folder().root().display())
    }
}

/// No service of its own: what a kit that is served no files has besides its resources.
struct Nothing;

impl HostService for Nothing {
    fn services(&self) -> Vec<String> {
        Vec::new()
    }

    fn serve(&self, method: &str, _params: Value) -> Result<Value, RpcError> {
        Err(RpcError::method_not_found(method))
    }
}

/// Another host's services, and `resources` too.
pub struct WithResources {
    inner: Arc<dyn HostService>,
    resources: KitResources,
}

impl WithResources {
    #[must_use]
    pub fn new(inner: Option<Arc<dyn HostService>>, resources: KitResources) -> Self {
        Self { inner: inner.unwrap_or_else(|| Arc::new(Nothing)), resources }
    }
}

impl HostService for WithResources {
    fn services(&self) -> Vec<String> {
        let mut services = self.inner.services();
        services.push(HOST_SERVICE_RESOURCES.to_owned());
        services
    }

    fn serve(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if method != "resources.fetch" {
            return self.inner.serve(method, params);
        }
        let asked: ResourcesFetchParams = serde_json::from_value(params).map_err(|error| RpcError::invalid_params(error.to_string()))?;
        let files = asked.paths.into_iter().map(|path| self.resources.fetch(path)).collect();
        serde_json::to_value(ResourcesFetchResult { files }).map_err(|error| RpcError::internal(error.to_string()))
    }
}
