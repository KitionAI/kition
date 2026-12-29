//! One window of Kition: its workspace, its runtime, its watcher and its store lock, and the workspace
//! switching that touches several of them at once. [`Shared`] is what every window has in common.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, watch};

use crate::bootstrap::CommunityBootstrap;
use crate::env::DesktopEnv;
use crate::kit_files::Places;
use crate::open_files::ExternalFiles;
use crate::proxy::ProxyManager;
use crate::secure_store::SecureStore;
use crate::supervisor::{SAVES_END_WITHIN, Supervisor};
use crate::windows::CLOSING;
use crate::workspace::docstore::lock::StoreLocks;
use crate::workspace::files;
use crate::workspace::guarded::GuardedWrites;
use crate::workspace::registry::Registry;
use crate::workspace::watcher::WorkspaceWatcher;
use crate::workspace_window::Screen;

pub const MAIN_WINDOW: &str = "main";
/// Where the renderer keeps the person's settings in the secure store.
const SETTINGS_STORAGE_KEY: &str = "kition.desktop.settings.v1";
pub const DOCUMENT_EXTERNAL_CHANGE_EVENT: &str = "desktop:document:external-change";
/// Sent when this Kition's access to the workspace's document store changes.
pub const DOCUMENT_STORE_ACCESS_EVENT: &str = "desktop:document-store:access";

/// What every window of Kition shares.
pub struct Shared {
    /// The folder of the app's own data (settings, the list of workspaces, installation id).
    pub data_dir: PathBuf,
    pub app_version: String,
    pub secure: SecureStore,
    pub bootstrap: CommunityBootstrap,
    pub registry: Mutex<Registry>,
    pub proxy: Mutex<ProxyManager>,
    /// One write at a time to a file: a workspace may be in another one's folder, so two windows can
    /// write the same file.
    pub guarded: GuardedWrites,
    /// The `kit.json` of every kit package the renderer is served with, for the runtimes' kits.
    pub kit_manifests: OnceLock<Vec<String>>,
    /// The dev server's origin under `tauri dev`, which the runtimes must let through.
    pub dev_origin: OnceLock<String>,
}

impl Shared {
    pub fn new(data_dir: &Path, app_version: &str) -> Self {
        let secure = SecureStore::new(data_dir);
        let mut proxy = ProxyManager::new(data_dir);
        proxy.load(&secure);
        Self {
            data_dir: data_dir.to_path_buf(),
            app_version: app_version.to_owned(),
            bootstrap: CommunityBootstrap::new(data_dir),
            registry: Mutex::new(Registry::new(data_dir)),
            secure,
            proxy: Mutex::new(proxy),
            guarded: GuardedWrites::default(),
            kit_manifests: OnceLock::new(),
            dev_origin: OnceLock::new(),
        }
    }

    pub fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn proxy(&self) -> MutexGuard<'_, ProxyManager> {
        self.proxy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One value of the person's saved settings, by its JSON pointer.
    pub fn saved_setting(&self, pointer: &str) -> Option<Value> {
        let raw = self.secure.get(SETTINGS_STORAGE_KEY).ok()?;
        let settings = serde_json::from_str::<Value>(&raw).ok()?;
        settings.pointer(pointer).cloned()
    }

    /// The proxy-aware client for requests the desktop makes for the user.
    pub fn http(&self) -> reqwest::Client {
        let proxy = self.proxy().active_url();
        let mut builder = reqwest::Client::builder();
        if let Some(proxy) = proxy.and_then(|url| reqwest::Proxy::all(url).ok()) {
            builder = builder.proxy(proxy);
        }
        builder.build().unwrap_or_default()
    }
}

pub struct Desktop {
    /// The window's name in the shell: [`MAIN_WINDOW`] for the first one.
    pub label: String,
    pub shared: Arc<Shared>,
    env: RwLock<DesktopEnv>,
    active_workspace: RwLock<String>,
    pub supervisor: Supervisor,
    watcher: Mutex<Option<WorkspaceWatcher>>,
    /// The active workspace's document store lock (one writer per store).
    pub store_locks: Arc<StoreLocks>,
    /// Kept for reading by what writes the workspace's files, and whole by what ends or changes the
    /// workspace; `true` once the window is closed.
    gate: Arc<tokio::sync::RwLock<bool>>,
    /// How many writes of the page are under way ([`Writing`]).
    writes: Arc<watch::Sender<usize>>,
    /// The window changes its workspace, or closes: one at a time.
    pub moves: tokio::sync::Mutex<()>,
    closing: watch::Sender<bool>,
    /// The file of the tab in front; empty without one.
    document: Mutex<String>,
    /// The window is being created at this moment (`window::show`).
    pub appears: AtomicBool,
    /// Whether Save As has something to save (`menu::set_save_as_enabled`).
    pub save_as: AtomicBool,
    /// The files from outside the workspace that are open here.
    pub external: ExternalFiles,
    /// The places outside the workspace the person chose here.
    pub places: Places,
    /// The files the system handed over, until the page takes them.
    pub waiting: Mutex<Vec<PathBuf>>,
}

/// A write of the window's page, until it is dropped.
#[derive(Debug)]
pub struct Writing {
    _gate: OwnedRwLockReadGuard<bool>,
    writes: Arc<watch::Sender<usize>>,
}

impl Drop for Writing {
    fn drop(&mut self) {
        self.writes.send_modify(|writes| *writes -= 1);
    }
}

/// Nothing works for the window, and its page's writes wait, until it is dropped.
pub type Halted = OwnedRwLockWriteGuard<bool>;

pub fn io_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Runs blocking filesystem work off the async executor.
pub async fn blocking<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> std::io::Result<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(io_error)?
        .map_err(io_error)
}

impl Desktop {
    pub fn new(label: &str, env: DesktopEnv, shared: Arc<Shared>) -> Self {
        Self {
            label: label.to_owned(),
            supervisor: Supervisor::new(label, env.clone(), Arc::clone(&shared)),
            shared,
            env: RwLock::new(env),
            active_workspace: RwLock::default(),
            watcher: Mutex::default(),
            store_locks: Arc::default(),
            gate: Arc::default(),
            writes: Arc::new(watch::Sender::new(0)),
            moves: tokio::sync::Mutex::default(),
            closing: watch::Sender::new(false),
            document: Mutex::default(),
            appears: AtomicBool::new(false),
            save_as: AtomicBool::new(false),
            external: ExternalFiles::default(),
            places: Places::default(),
            waiting: Mutex::default(),
        }
    }

    /// The window on the screen, when it is there.
    pub fn window<R: Runtime>(&self, app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
        app.get_webview_window(&self.label)
    }

    pub fn env(&self) -> DesktopEnv {
        self.env
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn workspace_root(&self) -> PathBuf {
        let env = self.env();
        if env.workspace_dir.as_os_str().is_empty() {
            env.data_dir.join("workspace")
        } else {
            env.workspace_dir
        }
    }

    pub fn active_workspace(&self) -> String {
        self.active_workspace
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The window shows the workspace `path` from now on (empty: none).
    pub fn show_workspace(&self, path: &str) {
        *self
            .active_workspace
            .write()
            .unwrap_or_else(PoisonError::into_inner) = path.to_owned();
        if !path.is_empty() {
            self.env
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .workspace_dir = PathBuf::from(path);
        }
    }

    /// The file of the tab in front; empty without one.
    pub fn document(&self) -> String {
        self.document
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn show_document(&self, name: &str) {
        name.clone_into(&mut self.document.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Before the page's command writes in the workspace, and until that has ended: the window keeps
    /// its workspace meanwhile, and does not close. It waits while the window changes its workspace.
    pub async fn writing(&self) -> Result<Writing, String> {
        let gate = Arc::clone(&self.gate).read_owned().await;
        if *gate {
            return Err(CLOSING.into());
        }
        self.writes.send_modify(|writes| *writes += 1);
        Ok(Writing {
            _gate: gate,
            writes: Arc::clone(&self.writes),
        })
    }

    /// Waits until neither the runtime nor the page writes a file, for a while; whether it came to
    /// that.
    pub async fn saves_end(&self) -> bool {
        let page = async {
            let mut writes = self.writes.subscribe();
            let ended = writes.wait_for(|writes| *writes == 0);
            matches!(
                tokio::time::timeout(SAVES_END_WITHIN, ended).await,
                Ok(Ok(_))
            )
        };
        let (runtime, page) = tokio::join!(self.supervisor.saves_end(), page);
        runtime && page
    }

    pub fn mark_self_write(&self, path: &Path) {
        if let Some(watcher) = self
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            watcher.mark_self_write(path);
        }
    }

    pub fn registry_snapshot(&self) -> Value {
        let mut listing = serde_json::to_value(self.shared.registry().list()).unwrap_or_default();
        if let Some(object) = listing.as_object_mut() {
            object.insert(
                "active_vault_path".into(),
                Value::String(self.active_workspace()),
            );
        }
        listing
    }

    /// Picks the first window's workspace on startup: the one `requested` (it was open before Kition
    /// restarted), the last active one (unless Settings has General > Restore workspace on launch off:
    /// then none is open, and the launcher shows), or the default workspace on a fresh install.
    pub fn restore_workspace(&self, requested: Option<&str>) {
        let shared = &self.shared;
        let restore =
            shared.saved_setting("/general/restoreWorkspaceOnLaunch") != Some(json!(false));
        let mut registry = shared.registry();
        registry.load();
        let default_vault = shared.data_dir.join("workspace");
        if let Err(error) = registry.seed_default(&default_vault) {
            eprintln!("failed to seed default workspace: {error}");
        }
        let mut active = registry.at_launch(requested, restore);
        if !active.is_empty() {
            if std::fs::metadata(&active).is_ok_and(|metadata| metadata.is_dir()) {
                if requested.is_some() {
                    let _ = registry.add(&active, "", "");
                    let _ = registry.set_active(&active);
                }
                self.show_workspace(&active);
            } else {
                let _ = registry.clear_active();
                active.clear();
            }
        }
        if active.is_empty() && registry.was_missing {
            let default_path = default_vault.to_string_lossy().into_owned();
            let seeded = std::fs::create_dir_all(&default_vault)
                .and_then(|()| registry.set_active(&default_path).map(|_| ()));
            match seeded {
                Ok(()) => self.show_workspace(&default_path),
                Err(error) => eprintln!("failed to seed default workspace: {error}"),
            }
        }
        self.supervisor.set_workspace_dir(&self.workspace_root());
    }

    /// Follows what other programs do in the workspace, when one is open.
    pub fn start_watcher(&self, screen: &impl Screen) {
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        *watcher = None;
        let root = self.active_workspace();
        if root.is_empty() {
            return;
        }
        let (screen, label) = (screen.clone(), self.label.clone());
        match WorkspaceWatcher::start(Path::new(&root), move |payload| {
            screen.tell(&label, DOCUMENT_EXTERNAL_CHANGE_EVENT, json!(payload));
        }) {
            Ok(started) => *watcher = Some(started),
            Err(error) => {
                eprintln!(
                    "workspace-watcher failed to start, falling back to probe-only mode: {error}"
                );
            }
        }
    }

    fn stop_watcher(&self) {
        *self.watcher.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Starts what works for the window: its watcher, the news about its store lock (a Kition that
    /// takes it over, or loses it), and its runtime.
    pub async fn start(&self, screen: &impl Screen) -> Result<(), String> {
        let (notices, label) = (screen.clone(), self.label.clone());
        self.store_locks.on_change(move |status| {
            notices.tell(&label, DOCUMENT_STORE_ACCESS_EVENT, status);
        });
        self.start_watcher(screen);
        self.supervisor.start().await.map(|_| ())
    }

    /// Ends all that works for the window, once the page's writes and the runtime's have: nothing
    /// touches the workspace any more, and another window or program may have it. The page's writes
    /// wait until the answer is dropped.
    pub async fn halt(&self) -> Halted {
        let gate = Arc::clone(&self.gate).write_owned().await;
        self.stop_watcher();
        self.supervisor.stop().await;
        self.store_locks.release();
        gate
    }

    /// The page is gone for good, and with it all that only its tabs could name.
    pub fn page_ended(&self) {
        self.show_document("");
        self.save_as.store(false, Ordering::Relaxed);
        self.external.forget_all();
        self.places.forget_all();
        crate::transfers::forget_window(&self.label);
    }

    /// The window is closed: refuses its page's commands from now on, and ends all that works for it,
    /// however long a file takes that is being saved.
    pub async fn close(&self) {
        self.closing.send_replace(true);
        let _move = self.moves.lock().await;
        while !self.saves_end().await {
            tracing::warn!(window = %self.label, "a closed window is still saving a file");
        }
        *self.halt().await = true;
        self.page_ended();
    }

    /// Waits until the window closes.
    pub async fn closes(&self) {
        let _ = self.closing.subscribe().wait_for(|closing| *closing).await;
    }

    pub fn is_closing(&self) -> bool {
        *self.closing.borrow()
    }

    pub async fn document_list(&self) -> Result<Value, String> {
        let root = self.workspace_root();
        blocking(move || files::list(&root)).await
    }
}
