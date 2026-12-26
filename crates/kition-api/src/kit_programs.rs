//! The kits' programs on this computer (Settings, Kits). Kition shows every kit's file in the editor
//! it ships; the kit's program is what edits a file no editor has open, for other AI apps and for
//! scripts. The programs are in the store of the `kition` command line under `~/.kition`
//! (`kition_cli::shelf`), so what a person downloads or removes here is what those use. A program is
//! always the one `kits/kits.lock.json` pins with the kit's editor, checked by its size and integrity.
//!
//! - `GET /kits/programs`: every kit of this build and how its program stands, and what is on the disk.
//! - `POST /kits/programs/{kit}`: starts downloading or updating it; the answer is the state then.
//!   How far it is, and why it failed, is in the state.
//! - `DELETE /kits/programs/{kit}`: removes it, every version.
//! - `GET /kits/programs/{kit}/commands`: which of the kit's commands its program keeps from agents.
//! - `GET /kits/shared-files`: the fonts and other files the kits share (`kit_resources.rs`).
//! - `DELETE /kits/shared-files`: removes those no kit lists any more.
//!
//! Only Kition's own window, with this launch's token, may ask: not an agent with a scoped token.
//!
//! The `kition` command line is told the same pins ([`write_host_pins`]), so it installs the programs this
//! page would.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::extract::{FromRef, FromRequestParts, Path as Name, State};
use axum::http::request::Parts;
use axum::response::Response;
use axum::routing::{get, post};
use kition_cli::home::Home;
use kition_cli::index::Archive;
use kition_cli::shelf::{HostKit, Shelf};
use kition_core::{AppError, AppResult};
use kition_http::gate::Access;
use kition_http::{AuthConfig, CurrentUser, ok};
use kition_kits::KitDefinition;
use kition_resources::registry::Registries;
use kition_resources::{Install, Lock};
use semver::Version;
use serde::Deserialize;
use serde_json::{Value, json};

/// The kit packages this build ships, with the programs of the same versions.
const PINS: &str = include_str!("../../../kits/kits.lock.json");

/// A kit's pin, the part this module reads.
#[derive(Deserialize)]
struct Pin {
    scope: String,
    version: String,
    #[serde(default)]
    platforms: BTreeMap<String, Package>,
}

#[derive(Deserialize)]
struct Package {
    integrity: String,
    size: u64,
}

#[derive(Clone)]
pub struct KitProgramsState {
    auth: AuthConfig,
    shelf: Shelf,
    /// The kits of this build, for what each keeps from agents.
    kits: Vec<&'static KitDefinition>,
    /// The shared files that come with this Kition, by their names in the folder.
    included: BTreeSet<String>,
}

impl FromRef<KitProgramsState> for AuthConfig {
    fn from_ref(state: &KitProgramsState) -> Self {
        state.auth.clone()
    }
}

impl KitProgramsState {
    /// For the kits of this build, `locks` their lists of shared files by short name; the programs are
    /// under `home` (`~/.kition`).
    pub fn new(
        auth: AuthConfig,
        kits: Vec<&'static KitDefinition>,
        locks: &[(String, Lock)],
        home: &Path,
    ) -> Self {
        let registries = Registries::from_env(std::env::home_dir().as_deref());
        Self::over(auth, kits, locks, home, PINS, registries)
    }

    fn over(
        auth: AuthConfig,
        kits: Vec<&'static KitDefinition>,
        locks: &[(String, Lock)],
        home: &Path,
        pins: &str,
        registries: Registries,
    ) -> Self {
        let included = locks
            .iter()
            .flat_map(|(_, lock)| &lock.files)
            .filter(|file| file.install == Install::Kit)
            .map(kition_resources::LockedFile::name)
            .collect();
        let shelf = Shelf::new(Home::at(home), registries, host_kits(&kits, locks, pins));
        Self {
            auth,
            shelf,
            kits,
            included,
        }
    }
}

/// `kits` as the store takes them, each with its pin's programs. A kit `pins` does not name (one built
/// here) has no program to download.
fn host_kits(kits: &[&KitDefinition], locks: &[(String, Lock)], pins: &str) -> Vec<HostKit> {
    let pins: BTreeMap<String, Value> = serde_json::from_str(pins).unwrap_or_default();
    kits.iter()
        .filter_map(|kit| {
            let name = kit.short_name().to_owned();
            let pin = pins
                .get(&name)
                .and_then(|pin| Pin::deserialize(pin).ok())
                .and_then(|pin| {
                    let scope = pin.scope;
                    let programs = pin.platforms.into_iter().map(|(platform, package)| {
                        let archive = Archive {
                            package: format!("{scope}/{name}-{platform}"),
                            size: package.size,
                            integrity: package.integrity,
                        };
                        (platform, archive)
                    });
                    Some((Version::parse(&pin.version).ok()?, programs.collect()))
                });
            let (version, programs) = match pin {
                Some(pin) => pin,
                None => (Version::parse(kit.version).ok()?, BTreeMap::new()),
            };
            Some(HostKit {
                version,
                protocol: kit.protocol.unwrap_or_default().to_owned(),
                programs,
                lock: locks
                    .iter()
                    .find(|(kit, _)| *kit == name)
                    .map(|(_, lock)| lock.clone()),
                name,
            })
        })
        .collect()
}

/// The file in the Kition home that tells the `kition` command line what this Kition wants.
pub(crate) fn host_pins_file(home: &Path) -> PathBuf {
    Home::at(home).kits().join("host.json")
}

/// What this Kition wants of `kits`, as the `kition` command line reads it (kition-sdk,
/// `kition_cli::host_pins`): each one that has a program for this machine, at the version of its
/// editor. `version` is Kition's, `app` its file.
pub(crate) fn host_pins(kits: &[&KitDefinition], version: &str, app: &Path) -> Value {
    host_pins_of(kits, PINS, version, app)
}

fn host_pins_of(kits: &[&KitDefinition], pins: &str, version: &str, app: &Path) -> Value {
    let platform = kition_cli::home::platform();
    let wanted = host_kits(kits, &[], pins);
    let kits: serde_json::Map<String, Value> = kits
        .iter()
        .filter_map(|kit| {
            let wanted = wanted.iter().find(|one| one.name == kit.short_name())?;
            let pin = json!({
                "name": kit.name,
                "version": wanted.version.to_string(),
                "protocol": wanted.protocol,
                "extensions": kit.extensions,
                "views": kit.views,
                "program": wanted.programs.get(&platform)?,
            });
            Some((wanted.name.clone(), pin))
        })
        .collect();
    let app = app.to_string_lossy();
    json!({ "format": 1, "host": "Kition Desktop", "version": version, "executable": app, "kits": kits })
}

/// Leaves `pins` in `home` (`~/.kition`) for the `kition` command line, whole or not at all.
pub(crate) fn write_host_pins(home: &Path, pins: &Value) -> AppResult<()> {
    kition_workspace::fsutil::write_json_atomic(&host_pins_file(home), pins)
}

/// The file a person starts this Kition from, which is there while Kition is installed.
pub(crate) fn this_app() -> Option<PathBuf> {
    let running = std::env::current_exe().ok()?;
    Some(app_file(running, &|name| std::env::var_os(name)))
}

/// An AppImage runs from a folder that goes when it quits: its file is the image.
fn app_file(running: PathBuf, env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    match (env("APPDIR"), env("APPIMAGE")) {
        (Some(mounted), Some(image)) if running.starts_with(&mounted) => PathBuf::from(image),
        _ => running,
    }
}

pub fn router(state: KitProgramsState) -> Router {
    Router::new()
        .route("/kits/programs", get(programs))
        .route("/kits/programs/{kit}", post(install).delete(remove))
        .route("/kits/programs/{kit}/commands", get(commands))
        .route("/kits/shared-files", get(shared_files).delete(clean))
        .with_state(state)
}

/// A request of Kition's own window.
pub(crate) struct Window;

impl<S> FromRequestParts<S> for Window
where
    AuthConfig: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppError> {
        CurrentUser::from_request_parts(parts, state).await?;
        match parts.extensions.get::<Access>() {
            Some(Access::Token) => Ok(Self),
            _ => Err(AppError::localized_unauthorized("auth.unauthorized")),
        }
    }
}

/// Runs `work`, which reads or writes the disk, off the runtime's threads.
pub(crate) async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(AppError::unhandled)
}

impl KitProgramsState {
    fn kit(&self, name: &str) -> AppResult<&'static KitDefinition> {
        self.kits
            .iter()
            .find(|kit| kit.short_name() == name)
            .copied()
            .ok_or_else(|| AppError::not_found(format!("no kit named `{name}` is in this Kition")))
    }

    /// The state after `change` of the kit `name`.
    async fn changed(
        self,
        name: String,
        change: impl FnOnce(&Shelf, &str) -> Result<bool, String> + Send + 'static,
    ) -> AppResult<Response> {
        self.kit(&name)?;
        let done = on_disk(move || change(&self.shelf, &name).map(|_| self.shelf.state()));
        done.await?.map(ok).map_err(AppError::conflict)
    }
}

async fn programs(_: Window, State(state): State<KitProgramsState>) -> AppResult<Response> {
    on_disk(move || state.shelf.state()).await.map(ok)
}

async fn install(
    _: Window,
    State(state): State<KitProgramsState>,
    Name(kit): Name<String>,
) -> AppResult<Response> {
    state.changed(kit, Shelf::install).await
}

async fn remove(
    _: Window,
    State(state): State<KitProgramsState>,
    Name(kit): Name<String>,
) -> AppResult<Response> {
    state.changed(kit, Shelf::remove).await
}

/// `closed` names commands, and families of them (`effect.*`); a command in `open` is offered though
/// its family is closed.
async fn commands(
    _: Window,
    State(state): State<KitProgramsState>,
    Name(kit): Name<String>,
) -> AppResult<Response> {
    let whole = state
        .kit(&kit)?
        .agent
        .editor_only
        .iter()
        .filter(|(key, _)| !key.contains('#'));
    let (closed, open): (Vec<_>, Vec<_>) = whole.partition(|(_, instead)| instead.is_some());
    let keys = |entries: Vec<&(&'static str, Option<&str>)>| -> Vec<&'static str> {
        entries.into_iter().map(|(key, _)| *key).collect()
    };
    Ok(ok(json!({ "closed": keys(closed), "open": keys(open) })))
}

async fn shared_files(_: Window, State(state): State<KitProgramsState>) -> AppResult<Response> {
    let files = on_disk(move || {
        let row = |file: kition_cli::resources::Listed| {
            json!({
                "included": state.included.contains(&file.file),
                "path": file.path,
                "file": file.file,
                "size": file.size,
                "here": file.here,
                "kits": file.kits,
                "license": file.license,
            })
        };
        state.shelf.files().into_iter().map(row).collect::<Vec<_>>()
    });
    Ok(ok(json!({ "files": files.await? })))
}

async fn clean(_: Window, State(state): State<KitProgramsState>) -> AppResult<Response> {
    let (files, bytes) = on_disk(move || state.shelf.clean())
        .await?
        .map_err(AppError::conflict)?;
    Ok(ok(json!({ "files": files, "bytes": bytes })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use http_body_util::BodyExt;
    use kition_cli::home::platform;
    use std::time::{Duration, Instant};
    use tower::ServiceExt;

    fn manifest(name: &str, editor_only: Value) -> String {
        json!({
            "khp": "1.0", "id": format!("kit.{name}"), "name": name, "version": "0.1.0", "license": "Apache-2.0",
            "formats": [{ "id": name, "extensions": [format!("k{name}")], "role": "edit" }],
            "agent": { "prefix": name, "editorOnly": editor_only },
            "headless": { "executable": format!("kition-{name}"), "protocol": "kition-kit/1" },
        })
        .to_string()
    }

    /// The routes for a note kit that is pinned and a table kit that is not, over a registry that
    /// cannot be reached.
    fn routes(home: &Path) -> Router {
        let db = kition_store::Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let kits = kition_kits::KitManager::discover(
            None,
            &kition_kits::KitSources {
                manifests: vec![
                    manifest(
                        "note",
                        json!({ "edit.copy": "edit.duplicate", "effect.*": "nothing", "file.export": false, "link.set#id": "ids" }),
                    ),
                    manifest("table", json!({})),
                ],
                kits_dir: None,
                executables: Vec::new(),
            },
        );
        let pins = json!({
            "$comment": "what it is",
            "note": {
                "scope": "@kition", "version": "0.2.0",
                "platforms": { platform(): { "integrity": "sha512-AAAA", "size": 7 } },
            },
        });
        let file = |path: &str, sha: char, install: &str| {
            let license = json!({ "id": "OFL-1.1", "text": "fonts/OFL.txt" });
            let from = "@kition/resource-fonts-a@1.0.0";
            let sha256 = sha.to_string().repeat(64);
            json!({ "path": path, "sha256": sha256, "size": 5, "install": install, "from": from, "license": license })
        };
        let lock = json!({ "format": 1, "files": [file("fonts/a/A.ttf", 'a', "kit"), file("fonts/b/B.ttf", 'b', "use")] });
        let lock = Lock::parse(&lock.to_string()).unwrap_or_else(|error| panic!("{error}"));
        router(KitProgramsState::over(
            AuthConfig { db },
            kits.definitions().collect(),
            &[("note".to_owned(), lock)],
            home,
            &pins.to_string(),
            Registries(vec!["nowhere://".to_owned()]),
        ))
    }

    async fn ask(
        routes: &Router,
        access: Option<Access>,
        method: Method,
        path: &str,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap_or_else(|error| panic!("{error}"));
        if let Some(access) = access {
            request.extensions_mut().insert(access);
        }
        let answer = routes.clone().oneshot(request).await;
        let answer = answer.unwrap_or_else(|error| panic!("{error}"));
        let status = answer.status();
        let body = answer.into_body().collect().await;
        let bytes = body.unwrap_or_else(|error| panic!("{error}")).to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        (status, body["data"].clone())
    }

    /// An answer of Kition's own window.
    async fn window(routes: &Router, method: Method, path: &str) -> (StatusCode, Value) {
        ask(routes, Some(Access::Token), method, path).await
    }

    /// Every kit this build ships is pinned with a program for this machine, from its npm package.
    #[test]
    fn the_pinned_packages_are_read() {
        let pins: BTreeMap<String, Value> =
            serde_json::from_str(PINS).unwrap_or_else(|error| panic!("{error}"));
        let kits = pins.iter().filter(|(_, pin)| pin.is_object());
        let mut read = 0;
        for (kit, pin) in kits {
            let pin = Pin::deserialize(pin).unwrap_or_else(|error| panic!("{kit}: {error}"));
            assert!(Version::parse(&pin.version).is_ok(), "{kit}");
            assert!(pin.platforms.contains_key(&platform()), "{kit}");
            read += 1;
        }
        assert!(read > 0);
    }

    /// A kit's manifest that edits `extensions` and views `views`.
    fn formats(name: &str, extensions: Value, views: Value) -> String {
        json!({
            "khp": "1.0", "id": format!("kit.{}", name.to_lowercase()), "name": name, "version": "0.1.0", "license": "Apache-2.0",
            "formats": [
                { "id": name.to_lowercase(), "extensions": extensions, "role": "edit" },
                { "id": "others", "extensions": views, "role": "view" },
            ],
            "agent": { "prefix": name.to_lowercase() },
            "headless": { "executable": "kition-kit", "protocol": "kition-kit/1" },
        })
        .to_string()
    }

    /// What the `kition` command line reads is what this Kition writes: kition-sdk's tests read
    /// `crates/kition-cli/tests/fixtures/host-pins/host.json`, and the file here is a copy of it. A kit
    /// with no program for this machine is not in it.
    #[test]
    fn the_command_line_is_told_the_kits_and_their_programs() {
        let expected = include_str!("../tests/fixtures/host-pins/host.json");
        let mut expected: Value =
            serde_json::from_str(&expected.replace("{platform}", &platform()))
                .unwrap_or_else(|error| panic!("{error}"));
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let app = home.path().join("Kition");
        expected["executable"] = json!(app);

        let manifests = [
            formats("Note", json!(["md"]), json!([])),
            formats("Sheet", json!(["xlsx", "xls", "csv"]), json!(["ods"])),
            formats("Table", json!(["ktable"]), json!([])),
            formats("Board", json!(["kboard"]), json!([])),
        ];
        let kits: Vec<&KitDefinition> = manifests
            .iter()
            .map(|text| {
                KitDefinition::from_manifest_text(text).unwrap_or_else(|error| panic!("{error}"))
            })
            .collect();
        let pin = |version: &str, platform: &str, size: u64, integrity: &str| {
            let integrity = format!("sha512-{}==", integrity.repeat(86));
            json!({ "scope": "@kition", "version": version, "platforms": { platform: { "integrity": integrity, "size": size } } })
        };
        let pins = json!({
            "note": pin("0.2.2026122602", &platform(), 11_534_336, "a"),
            "sheet": pin("0.2.2026122601", &platform(), 9_123_456, "b"),
            "table": pin("0.2.2026122601", "plan9-mips", 1, "c"),
        });
        let told = host_pins_of(&kits, &pins.to_string(), "0.2.2026122611", &app);
        assert_eq!(told, expected);

        let file = home.path().join("kits/host.json");
        let read = || -> Value {
            let text = std::fs::read_to_string(&file).unwrap_or_else(|error| panic!("{error}"));
            serde_json::from_str(&text).unwrap_or_else(|error| panic!("{error}"))
        };
        for pins in [json!({ "format": 1 }), told] {
            write_host_pins(home.path(), &pins).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(read(), pins);
        }
        let left = std::fs::read_dir(home.path().join("kits")).map(Iterator::count);
        assert_eq!(left.ok(), Some(1), "no half-written file stays");
        assert!(write_host_pins(&file, &json!({})).is_err(), "no such home");
    }

    #[test]
    fn an_app_image_is_its_file_and_not_the_folder_it_runs_from() {
        let env = |image: &'static [(&str, &str)]| {
            move |name: &str| {
                let found = image.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| OsString::from(value))
            }
        };
        let running = || PathBuf::from("/tmp/.mount_KitionX/usr/bin/kition");
        let own = env(&[
            ("APPDIR", "/tmp/.mount_KitionX"),
            ("APPIMAGE", "/home/me/Kition.AppImage"),
        ]);
        assert_eq!(
            app_file(running(), &own),
            PathBuf::from("/home/me/Kition.AppImage")
        );
        // Started by another program that is an AppImage.
        let others = env(&[
            ("APPDIR", "/tmp/.mount_Terminal"),
            ("APPIMAGE", "/home/me/Terminal.AppImage"),
        ]);
        assert_eq!(app_file(running(), &others), running());
        assert_eq!(app_file(running(), &env(&[])), running());
    }

    #[tokio::test]
    async fn the_window_sees_every_kit_and_why_a_download_failed() {
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let routes = routes(home.path());
        let (status, state) = window(&routes, Method::GET, "/kits/programs").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(state["folder"], json!(home.path()));
        assert_eq!(
            state["storage"],
            json!({ "kits": 0, "resources": 0, "unused": 0 })
        );
        assert_eq!(
            state["kits"],
            json!([
                { "kit": "note", "wanted": "0.2.0", "inUse": null, "pinned": false, "size": 0, "downloadSize": 7, "state": "absent" },
                { "kit": "table", "wanted": "0.1.0", "inUse": null, "pinned": false, "size": 0, "downloadSize": null, "state": "absent" },
            ])
        );

        let (status, state) = window(&routes, Method::POST, "/kits/programs/note").await;
        assert_eq!(status, StatusCode::OK);
        let mut note = state["kits"][0].clone();
        let start = Instant::now();
        while note["state"] != "failed" {
            assert!(start.elapsed() < Duration::from_secs(60), "{note}");
            tokio::time::sleep(Duration::from_millis(20)).await;
            note = window(&routes, Method::GET, "/kits/programs").await.1["kits"][0].clone();
        }
        assert!(
            note["why"].as_str().is_some_and(|why| !why.is_empty()),
            "{note}"
        );

        let (status, state) = window(&routes, Method::DELETE, "/kits/programs/note").await;
        assert_eq!(
            (status, &state["kits"][0]["state"]),
            (StatusCode::OK, &json!("absent"))
        );
        for (path, expected) in [
            ("/kits/programs/table", StatusCode::CONFLICT),
            ("/kits/programs/other", StatusCode::NOT_FOUND),
        ] {
            assert_eq!(
                window(&routes, Method::POST, path).await.0,
                expected,
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn the_window_lists_shared_files_and_what_a_program_keeps_from_agents() {
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let unused = home
            .path()
            .join("resources/fonts")
            .join(format!("{}.ttf", "c".repeat(64)));
        std::fs::create_dir_all(unused.parent().unwrap_or(home.path()))
            .unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(&unused, b"old").unwrap_or_else(|error| panic!("{error}"));
        let routes = routes(home.path());
        let row = |path: Value,
                   sha: char,
                   size: u64,
                   here: bool,
                   included: bool,
                   kits: Value,
                   license: Value| {
            json!({
                "path": path, "file": format!("fonts/{}.ttf", sha.to_string().repeat(64)), "size": size,
                "here": here, "included": included, "kits": kits, "license": license,
            })
        };
        let listed = [
            row(
                json!("fonts/a/A.ttf"),
                'a',
                5,
                false,
                true,
                json!(["note"]),
                json!("OFL-1.1"),
            ),
            row(
                json!("fonts/b/B.ttf"),
                'b',
                5,
                false,
                false,
                json!(["note"]),
                json!("OFL-1.1"),
            ),
        ];
        let (status, files) = window(&routes, Method::GET, "/kits/shared-files").await;
        assert_eq!(status, StatusCode::OK);
        let left = row(Value::Null, 'c', 3, true, false, json!([]), Value::Null);
        assert_eq!(files["files"], json!([listed[0], listed[1], left]));
        let (_, cleaned) = window(&routes, Method::DELETE, "/kits/shared-files").await;
        assert_eq!(cleaned, json!({ "files": 1, "bytes": 3 }));
        assert!(!unused.exists());
        let (_, files) = window(&routes, Method::GET, "/kits/shared-files").await;
        assert_eq!(files["files"], json!(listed));

        let (status, kept) = window(&routes, Method::GET, "/kits/programs/note/commands").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(kept["open"], json!(["file.export"]));
        let closed: Vec<&str> = kept["closed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for command in ["edit.copy", "effect.*", "file.render"] {
            assert!(closed.contains(&command), "{command}: {closed:?}");
        }
        assert!(
            !closed.iter().any(|command| command.contains('#')),
            "{closed:?}"
        );
    }

    #[tokio::test]
    async fn only_the_window_manages_the_kits_programs() {
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let routes = routes(home.path());
        for (method, path) in [
            (Method::GET, "/kits/programs"),
            (Method::POST, "/kits/programs/note"),
            (Method::DELETE, "/kits/programs/note"),
            (Method::GET, "/kits/programs/note/commands"),
            (Method::GET, "/kits/shared-files"),
            (Method::DELETE, "/kits/shared-files"),
        ] {
            let (status, _) = ask(&routes, None, method.clone(), path).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        }
    }
}
