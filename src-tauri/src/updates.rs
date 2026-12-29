//! Signed in-app updates. The manifest comes from kition.ai, which serves
//! the one published on GitHub Releases; when kition.ai cannot be reached,
//! from GitHub itself. The renderer sees the same
//! state machine as before: idle, checking, available, downloading,
//! downloaded, up-to-date, unsupported, or error.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

pub const UPDATES_EVENT: &str = "desktop:updates:state";
const STABLE_ENDPOINTS: [&str; 2] = [
    "https://kition.ai/api/desktop/update/stable/latest.json?target={{target}}&arch={{arch}}&version={{current_version}}",
    "https://github.com/KitionAI/kition/releases/latest/download/latest.json",
];
const BETA_ENDPOINTS: [&str; 2] = [
    "https://kition.ai/api/desktop/update/beta/latest.json?target={{target}}&arch={{arch}}&version={{current_version}}",
    "https://github.com/KitionAI/kition/releases/download/updater-beta/latest.json",
];
const PROGRESS_THROTTLE: Duration = Duration::from_millis(250);
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(30);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// Error kinds the settings page explains differently.
pub fn classify_error(message: &str) -> &'static str {
    let patterns: [(&str, &str); 4] = [
        (
            "network",
            r"(?i)ENOTFOUND|ETIMEDOUT|EAI_AGAIN|ERR_(?:CONNECTION_CLOSED|CONNECTION_RESET|INTERNET_DISCONNECTED|NAME_NOT_RESOLVED|NETWORK_CHANGED|TIMED_OUT)|ECONNREFUSED|ECONNRESET|EHOSTUNREACH|error sending request|dns error|connection refused|timed out|tcp connect",
        ),
        (
            "verification",
            r"(?i)sha512|code signature|blockmap|signature",
        ),
        ("disk", r"(?i)ENOSPC|disk space|no space left"),
        ("rate-limit", r"(?i)rate limit|\b403\b|forbidden"),
    ];
    patterns
        .iter()
        .find(|(_, pattern)| Regex::new(pattern).is_ok_and(|regex| regex.is_match(message)))
        .map(|(kind, _)| *kind)
        .unwrap_or("other")
}

fn pubkey() -> &'static str {
    option_env!("KITION_UPDATER_PUBKEY")
        .unwrap_or_default()
        .trim()
}

/// An update one of the two channels offers.
struct Found {
    beta: bool,
    update: Update,
}

pub struct UpdateManager {
    state: Mutex<Value>,
    update: tokio::sync::Mutex<Option<Found>>,
    bytes: Mutex<Option<Vec<u8>>>,
    beta: AtomicBool,
    auto_check: AtomicBool,
    last_broadcast: Mutex<Option<Instant>>,
    proxy: Mutex<Option<url::Url>>,
}

impl Default for UpdateManager {
    fn default() -> Self {
        Self {
            state: Mutex::new(json!({ "phase": "idle" })),
            update: tokio::sync::Mutex::new(None),
            bytes: Mutex::new(None),
            beta: AtomicBool::new(false),
            auto_check: AtomicBool::new(true),
            last_broadcast: Mutex::new(None),
            proxy: Mutex::new(None),
        }
    }
}

fn supported() -> Result<(), &'static str> {
    if cfg!(debug_assertions) {
        Err("dev build")
    } else if pubkey().is_empty() {
        Err("unsigned build")
    } else {
        Ok(())
    }
}

impl UpdateManager {
    pub fn state(&self) -> Value {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn phase(&self) -> String {
        self.state()
            .get("phase")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    fn set<R: Runtime>(&self, app: &AppHandle<R>, next: Value) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = next.clone();
        let _ = app.emit(UPDATES_EVENT, next);
    }

    fn set_progress<R: Runtime>(&self, app: &AppHandle<R>, next: Value) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = next.clone();
        let mut last = self
            .last_broadcast
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.is_some_and(|at| at.elapsed() < PROGRESS_THROTTLE) {
            return;
        }
        *last = Some(Instant::now());
        let _ = app.emit(UPDATES_EVENT, next);
    }

    fn set_error<R: Runtime>(&self, app: &AppHandle<R>, message: String) {
        let phase_at_error = self.phase();
        self.set(
            app,
            json!({
                "phase": "error",
                "message": message,
                "errorKind": classify_error(&message),
                "phaseAtError": phase_at_error,
            }),
        );
    }

    pub fn set_proxy(&self, proxy: Option<String>) {
        *self.proxy.lock().unwrap_or_else(PoisonError::into_inner) =
            proxy.and_then(|value| url::Url::parse(&value).ok());
    }

    pub fn set_auto_check(&self, enabled: bool) {
        self.auto_check.store(enabled, Ordering::Relaxed);
    }

    /// Chooses the channel of the next check, which this does not start: the page restores the
    /// person's choice through it too. What the other channel offered is let go, downloaded or not; a
    /// check or a download under way finds the channel changed when it ends.
    pub fn set_beta_channel<R: Runtime>(&self, app: &AppHandle<R>, enabled: bool) {
        if self.changes_channel(enabled) {
            self.set(app, json!({ "phase": "idle" }));
        }
    }

    /// Whether choosing the channel ends the offer of an update, whose download goes.
    fn changes_channel(&self, beta: bool) -> bool {
        let ends = self.beta.swap(beta, Ordering::Relaxed) != beta
            && matches!(self.phase().as_str(), "available" | "downloaded");
        if ends {
            *self.bytes.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        ends
    }

    /// The update found, when the channel it came from is still the chosen one.
    async fn found(&self) -> Option<Update> {
        let found = self.update.lock().await;
        found
            .as_ref()
            .filter(|found| found.beta == self.beta.load(Ordering::Relaxed))
            .map(|found| found.update.clone())
    }

    pub async fn check<R: Runtime>(&self, app: &AppHandle<R>) -> Value {
        if let Err(reason) = supported() {
            self.set(app, json!({ "phase": "unsupported", "reason": reason }));
            return self.state();
        }
        if matches!(
            self.phase().as_str(),
            "checking" | "downloading" | "downloaded"
        ) {
            return self.state();
        }
        self.set(app, json!({ "phase": "checking" }));
        let (beta, result) = loop {
            let beta = self.beta.load(Ordering::Relaxed);
            let [kition, github] = if beta {
                BETA_ENDPOINTS
            } else {
                STABLE_ENDPOINTS
            };
            // The anonymous install id goes to kition.ai only, never to GitHub.
            let result = match self
                .fetch(app, kition, kition_desktop::instance::id())
                .await
            {
                Ok(found) => Ok(found),
                Err(_) => self.fetch(app, github, None).await,
            };
            if self.beta.load(Ordering::Relaxed) == beta {
                break (beta, result);
            }
        };
        match result {
            Ok(Some(update)) => {
                let next = json!({
                    "phase": "available",
                    "version": update.version,
                    "releaseNotes": update.body,
                    "releaseDate": update.date.map(|date| date.to_string()),
                });
                *self.update.lock().await = Some(Found { beta, update });
                self.set(app, next);
            }
            Ok(None) => self.set(
                app,
                json!({ "phase": "up-to-date", "currentVersion": app.package_info().version.to_string() }),
            ),
            Err(message) => self.set_error(app, message),
        }
        self.state()
    }

    async fn fetch<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        endpoint: &str,
        instance: Option<String>,
    ) -> Result<Option<Update>, String> {
        let endpoint = url::Url::parse(endpoint).map_err(|error| error.to_string())?;
        let mut builder = app
            .updater_builder()
            // Windows ends the process as its installer starts, the windows closed and the data written
            // before that (`reopen.rs`). The usual way clears what the app holds first, also when the
            // person refuses the installer and Kition goes on.
            .on_before_exit(|| {})
            .pubkey(pubkey())
            .endpoints(vec![endpoint])
            .map_err(|error| error.to_string())?;
        if let Some(instance) = instance {
            builder = builder
                .header(kition_desktop::instance::HEADER, instance)
                .map_err(|error| error.to_string())?;
        }
        if let Some(proxy) = self
            .proxy
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            builder = builder.proxy(proxy);
        }
        builder
            .build()
            .map_err(|error| error.to_string())?
            .check()
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn download<R: Runtime>(&self, app: &AppHandle<R>) -> Result<(), String> {
        if self.phase() != "available" {
            return Err("no update to download".into());
        }
        let update = self.found().await.ok_or("no update to download")?;
        self.set(
            app,
            json!({ "phase": "downloading", "percent": 0, "transferred": 0, "total": 0, "bytesPerSecond": 0 }),
        );
        let started = Instant::now();
        let mut transferred: u64 = 0;
        let result = update
            .download(
                |chunk, total| {
                    transferred += chunk as u64;
                    let total = total.unwrap_or(0);
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    let percent = if total > 0 {
                        transferred as f64 * 100.0 / total as f64
                    } else {
                        0.0
                    };
                    self.set_progress(
                        app,
                        json!({
                            "phase": "downloading",
                            "percent": percent,
                            "transferred": transferred,
                            "total": total,
                            "bytesPerSecond": (transferred as f64 / elapsed) as u64,
                        }),
                    );
                },
                || {},
            )
            .await;
        if self.found().await.is_none() {
            // The other channel was chosen meanwhile.
            self.set(app, json!({ "phase": "idle" }));
            self.check(app).await;
            return Ok(());
        }
        match result {
            Ok(bytes) => {
                *self.bytes.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
                self.set(
                    app,
                    json!({ "phase": "downloaded", "version": update.version }),
                );
                Ok(())
            }
            Err(error) => {
                let message = error.to_string();
                self.set_error(app, message.clone());
                Err(message)
            }
        }
    }

    /// Installs the downloaded update. The caller restarts the app. A failed install keeps the
    /// download, so that Retry installs it again (the phase stays `downloaded`).
    pub async fn install(&self) -> Result<(), String> {
        if self.phase() != "downloaded" {
            return Err("no downloaded update".into());
        }
        let update = self.found().await.ok_or("no downloaded update")?;
        install_kept(&self.bytes, |bytes| {
            update.install(bytes).map_err(|error| error.to_string())
        })
    }

    /// Checks shortly after launch and then every six hours.
    pub fn start<R: Runtime>(app: AppHandle<R>) {
        tauri::async_runtime::spawn(async move {
            let manager = app.state::<UpdateManager>();
            if let Err(reason) = supported() {
                manager.set(&app, json!({ "phase": "unsupported", "reason": reason }));
                return;
            }
            if !manager.auto_check.load(Ordering::Relaxed) {
                return;
            }
            tokio::time::sleep(FIRST_CHECK_DELAY).await;
            loop {
                if manager.auto_check.load(Ordering::Relaxed) {
                    manager.check(&app).await;
                }
                tokio::time::sleep(CHECK_INTERVAL).await;
            }
        });
    }
}

/// Runs `install` on the downloaded bytes in `bytes`, and lets them go only once it succeeded.
fn install_kept(
    bytes: &Mutex<Option<Vec<u8>>>,
    install: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut kept = bytes.lock().unwrap_or_else(PoisonError::into_inner);
    let downloaded = kept.as_deref().ok_or("no downloaded update")?;
    install(downloaded)?;
    *kept = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_install_keeps_the_download_for_retry() {
        let bytes = Mutex::new(Some(vec![1, 2, 3]));
        assert_eq!(
            install_kept(&bytes, |_| Err("the installer was refused".into())),
            Err("the installer was refused".to_owned())
        );
        let mut seen = Vec::new();
        assert_eq!(
            install_kept(&bytes, |downloaded| {
                seen = downloaded.to_vec();
                Ok(())
            }),
            Ok(())
        );
        assert_eq!(seen, [1, 2, 3]);
        assert_eq!(
            install_kept(&bytes, |_| Ok(())),
            Err("no downloaded update".to_owned())
        );
    }

    /// regressions/issue-update-of-the-other-channel: turning the beta channel off left the beta
    /// version that was downloaded ready to install.
    #[test]
    fn choosing_the_other_channel_lets_the_download_go() {
        let updates = UpdateManager::default();
        let phase = |phase: &str| {
            *updates.state.lock().unwrap_or_else(PoisonError::into_inner) =
                json!({ "phase": phase });
        };
        let kept = || {
            updates
                .bytes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        };
        *updates.bytes.lock().unwrap_or_else(PoisonError::into_inner) = Some(vec![1]);
        phase("downloaded");
        assert!(!updates.changes_channel(false), "the channel is the same");
        assert!(kept());
        assert!(updates.changes_channel(true));
        assert!(!kept());
        phase("available");
        assert!(updates.changes_channel(false));
        // Restoring the choice at the start ends nothing and asks nothing.
        phase("idle");
        assert!(!updates.changes_channel(true));
    }

    #[test]
    fn classifies_errors() {
        assert_eq!(
            classify_error("getaddrinfo ENOTFOUND github.com"),
            "network"
        );
        assert_eq!(classify_error("error sending request for url"), "network");
        assert_eq!(
            classify_error("signature verification failed"),
            "verification"
        );
        assert_eq!(classify_error("No space left on device"), "disk");
        assert_eq!(classify_error("HTTP 403 Forbidden"), "rate-limit");
        assert_eq!(classify_error("boom"), "other");
    }
}
