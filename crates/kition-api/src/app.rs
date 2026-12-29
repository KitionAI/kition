//! Dependency setup and route assembly.

use std::path::{Path, PathBuf};

use axum::Router;
use axum::response::IntoResponse;
use std::sync::Arc;

use kition_core::config::AppConfig;
use kition_core::{AppError, AppResult};
use kition_http::AuthConfig;
use kition_store::Db;
use kition_workspace::AssetStore;
use kition_workspacestorage::StateMirror;
use sha2::{Digest, Sha256};
use tower_http::services::ServeDir;

/// Shared dependencies, built once at startup.
#[derive(Clone)]
pub struct Deps {
    pub config: AppConfig,
    pub db: Db,
    pub workspace_id: String,
    pub upload_dir: PathBuf,
    pub workspace_dir: Option<PathBuf>,
    /// Kition Cloud sign-in; Kition Cloud models require an active session.
    pub portal: kition_desktop::PortalAuth,
    /// Model provider calls, shared by every AI feature.
    pub ai: kition_ai::engine::Engine,
    /// The workspace's chats, kept in its folder.
    pub chats: Option<StateMirror>,
    /// Kits for this workspace; they stop when the runtime restarts.
    pub kits: kition_kits::KitManager,
    /// The files the kits' routes are saving.
    pub saves: kition_kits_http::Saves,
    /// Tokens that open one route each, for agents the person started
    /// (`kition_http::gate::ScopedTokens`); they die with the launch.
    pub mcp_tokens: kition_http::gate::ScopedTokens,
}

impl Deps {
    /// Whether a Kition account is signed in, which Kition Cloud models need.
    pub fn ai_gate(&self) -> kition_ai::chat::AiGate {
        let portal = self.portal.clone();
        Arc::new(move || portal.signed_in())
    }

    pub fn auth(&self) -> AuthConfig {
        AuthConfig {
            db: self.db.clone(),
        }
    }
}

pub fn build_deps(mut config: AppConfig) -> AppResult<Deps> {
    if config.api_token.is_empty() {
        config.api_token = kition_http::gate::new_token();
    }
    let db = Db::open(&config.sqlite_path)?;

    let upload_dir = absolute(&config.upload_dir)?;
    std::fs::create_dir_all(&upload_dir)?;
    let workspace_dir = if config.workspace_dir.trim().is_empty() {
        None
    } else {
        let dir = absolute(&config.workspace_dir)?;
        std::fs::create_dir_all(&dir)?;
        Some(dir)
    };

    let chats = match &workspace_dir {
        Some(dir) => {
            let assets = AssetStore::new(dir, Some(&upload_dir))?;
            merge_old_assets(&assets);
            let database = absolute(&config.sqlite_path)?;
            let computer = kition_desktop::instance::computer_name(&database);
            Some(StateMirror::open(db.clone(), &assets, &computer)?)
        }
        None => None,
    };
    let workspace_id = chats
        .as_ref()
        .map_or_else(|| short_hash(""), |chats| chats.workspace_id().to_owned());
    let portal = kition_desktop::PortalAuth::new(&config.portal_base_url);
    let ai = kition_ai::engine::Engine::new(
        upload_dir.clone(),
        Some(kition_ai::engine::cloud_resolver(
            portal.cloud_session_provider(),
        )),
    );
    let kits = kition_kits::KitManager::discover(
        workspace_dir.clone(),
        &kition_kits::KitSources {
            manifests: config.kit_manifests.clone(),
            kits_dir: Some(config.kits_dir.trim())
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
            executables: kition_kits::KitSources::executables_from_env()
                .into_iter()
                .map(|(_, path)| path)
                .collect(),
        },
    )
    // Kition Desktop shows every kit in its editor (the kit packages it ships) and ships no
    // headless executable: the agent's kit tools reach a file through its open editor, and a file
    // no editor has open is opened in one the person does not see. The agent's own `show_document`
    // (`kition-context`) puts a file in front of the person.
    .with_editors()
    // A document is drawn with the fonts it names that are installed on this computer, as in
    // other programs.
    .with_fonts(Arc::new(kition_kit_host::SystemFonts::new()))
    .with_opener(kition_agent::OPEN_DOCUMENT_TOOL)
    // An earlier design is copied for the editor that opens it now, when a person opens it: an
    // agent's read opens and makes nothing.
    .with_refused_files({
        let root = workspace_dir.clone();
        Arc::new(move |path| kition_workspace::earlier_design::refusal(path, root.as_deref()))
    });
    let bridge = kits.bridge().clone();
    let kits = kits.with_unseen_opener(kition_agent::unseen_opener(bridge));
    write_token_file(&config, &upload_dir, workspace_dir.as_deref())?;
    Ok(Deps {
        chats,
        kits,
        saves: kition_kits_http::Saves::default(),
        portal,
        ai,
        config,
        db,
        workspace_id,
        upload_dir,
        workspace_dir,
        mcp_tokens: kition_http::gate::ScopedTokens::default(),
    })
}

pub fn router(deps: &Deps) -> Router {
    router_in(deps, crate::kit_resources::default_home())
}

/// The routes, with the kits' files outside the workspace in `home`, which the `kition` command line
/// shares.
fn router_in(deps: &Deps, home: Option<PathBuf>) -> Router {
    let api = Router::new()
        .merge(kition_ai::models::router(deps.auth()))
        .merge(kition_ai::chat::router(kition_ai::chat::ChatState {
            auth: deps.auth(),
            engine: deps.ai.clone(),
            ai_gate: deps.ai_gate(),
        }))
        .merge(kition_ai::generate::router(
            kition_ai::generate::GenerateState {
                auth: deps.auth(),
                engine: deps.ai.clone(),
                ai_gate: deps.ai_gate(),
            },
        ))
        .merge(kition_kits_http::router(kition_kits_http::KitsState {
            auth: deps.auth(),
            kits: deps.kits.clone(),
            saves: deps.saves.clone(),
        }));
    let api = api.merge(kition_desktop::router(kition_desktop::DesktopState {
        auth: deps.auth(),
        portal: deps.portal.clone(),
        callback_url: format!(
            "http://127.0.0.1:{}{}/desktop/portal/callback",
            deps.config.http_port, deps.config.api_prefix
        ),
        focus: kition_desktop::registered_app_focus(),
        window: deps.config.window.clone(),
    }));
    let agent = crate::agent::build(deps);
    let api = api.merge(crate::kit_images::router(
        crate::kit_images::KitImagesState {
            auth: deps.auth(),
            web: agent.web().clone(),
        },
    ));
    let api = api.merge(kition_agent::router(kition_agent::AgentState {
        auth: deps.auth(),
        agent: agent.clone(),
        ai_gate: deps.ai_gate(),
        workspace_id: deps
            .chats
            .as_ref()
            .map(|chats| chats.workspace_id().to_owned())
            .unwrap_or_default(),
    }));
    // Chats are kept in the workspace directory, when there is one.
    if let Some(chats) = &deps.chats {
        chats.set_turns(move |session_id| Some(Box::new(agent.hold_turn(session_id)?)));
        kition_workspacestorage::start_mirroring(chats.clone());
    }

    let kits: Vec<_> = deps.kits.definitions().collect();
    let names: Vec<String> = kits.iter().map(|kit| kit.short_name().to_owned()).collect();
    let api = match &home {
        Some(home) => {
            let api = if deps.config.one_install {
                let apps = crate::apps::AppsState::new(deps.auth(), home);
                api.merge(crate::apps::router(apps))
            } else {
                api
            };
            let locks = crate::kit_resources::locks_in(&names, &deps.config.kits_dir);
            api.merge(crate::kit_programs::router(
                crate::kit_programs::KitProgramsState::new(deps.auth(), kits, &locks, home),
            ))
        }
        None => api,
    };

    let mut app = Router::new()
        .merge(crate::system::root_router(deps))
        .nest(&deps.config.api_prefix, api)
        .nest_service(
            "/uploads",
            file_service(Router::new().fallback_service(ServeDir::new(&deps.upload_dir))),
        );
    if let Some(dir) = &deps.workspace_dir {
        app = app
            .nest_service(
                "/workspace-files",
                file_service(Router::new().fallback_service(ServeDir::new(dir))),
            )
            .nest_service("/kit-files", file_service(kit_files(dir)));
    }
    if let Some(home) = home {
        let resources =
            crate::kit_resources::KitResources::new(&names, &deps.config.kits_dir, &home);
        // A kit's own program, which a person developing a kit names (KITION_KIT_<KIT>_BINARY), asks for
        // the same files as its editor.
        // A draft that an agent left beside a file is compared and merged by the kit's program: the one
        // the person installed for the `kition` command line, for Kition ships none.
        let kits = deps.kits.clone().with_resources(resources.fetches());
        drop(kits.with_review_programs(crate::kit_programs::review_programs(&home)));
        app = app.nest_service("/kit-resources", file_service(resources.router()));
    }
    let routes = app
        .fallback(kition_http::not_found)
        .layer(axum::middleware::from_fn(
            kition_http::middleware::request_context,
        ));
    kition_http::guard(
        routes,
        kition_http::gate::ApiGate::with_scoped(
            &deps.config.api_token,
            &deps.config.api_prefix,
            deps.mcp_tokens.clone(),
        ),
        kition_http::cors::CorsPolicy::new(deps.config.allowed_origins.iter().cloned()),
    )
}

/// Moves the attachments an older runtime kept in `.kition/assets/` into the workspace's object
/// store, once (document-data plan D-2); what cannot be moved stays where it is.
fn merge_old_assets(assets: &AssetStore) {
    match assets.merge_old_assets() {
        Ok(report) => {
            if report.moved > 0 || report.removed {
                tracing::info!(
                    moved = report.moved,
                    removed = report.removed,
                    "moved .kition/assets into the workspace's object store"
                );
            }
            if !report.kept.is_empty() {
                tracing::warn!(kept = ?report.kept, "some of .kition/assets could not be moved and stays there");
            }
        }
        Err(err) => tracing::warn!(error = %err, ".kition/assets could not be moved"),
    }
}

/// A file service's answers never run as a page of the runtime's origin: `nosniff` on every file,
/// and a sandbox for the types a browser would run script in (a workspace HTML or SVG file opened
/// at its URL). PDFs keep their viewer.
fn file_service(files: Router) -> Router {
    files.layer(axum::middleware::map_response(
        |mut response: axum::response::Response| async move {
            let headers = response.headers_mut();
            headers.insert(
                axum::http::header::X_CONTENT_TYPE_OPTIONS,
                axum::http::HeaderValue::from_static("nosniff"),
            );
            let scriptable = headers
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .is_some_and(|mime| {
                    matches!(
                        mime.trim().to_ascii_lowercase().as_str(),
                        "text/html"
                            | "application/xhtml+xml"
                            | "image/svg+xml"
                            | "text/xml"
                            | "application/xml"
                    )
                });
            if scriptable {
                headers.insert(
                    axum::http::header::CONTENT_SECURITY_POLICY,
                    axum::http::HeaderValue::from_static("sandbox"),
                );
            }
            response
        },
    ))
}

/// Writes this launch's API token where trusted local clients read it: readable
/// by this account only, and never inside a folder the runtime serves, where a kit could read it.
fn write_token_file(
    config: &AppConfig,
    upload_dir: &Path,
    workspace_dir: Option<&Path>,
) -> AppResult<()> {
    let path = if config.api_token_file.trim().is_empty() {
        absolute(&config.sqlite_path)?.with_file_name("api-token")
    } else {
        absolute(&config.api_token_file)?
    };
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(parent)?;
    let real_parent = std::fs::canonicalize(parent)?;
    let served = [Some(upload_dir), workspace_dir]
        .into_iter()
        .flatten()
        .filter_map(|dir| std::fs::canonicalize(dir).ok());
    for dir in served {
        if real_parent.starts_with(&dir) {
            tracing::warn!(
                path = %path.display(),
                "not writing the API token inside a folder the runtime serves"
            );
            return Ok(());
        }
    }
    write_private(&path, config.api_token.as_bytes())?;
    Ok(())
}

/// Replaces `path` with `bytes`, readable and writable by this account only.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let temporary = path.with_extension("tmp");
    let _ = std::fs::remove_file(&temporary);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)
}

/// The workspace as kits read it: `host/read`, `host/stamp`, and lent reads by kit engines (Kit
/// UI protocol). Like `/workspace-files`, but it never serves a hidden file or folder, Kition's
/// own store `.kition/` (other documents' KDM states and comment threads) among them, nor a file a
/// link leads to outside the workspace (rule LR2).
fn kit_files(dir: &Path) -> Router {
    let root = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    Router::new()
        .fallback_service(ServeDir::new(dir))
        .layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let refused = !kit_may_read(&root, request.uri().path());
                async move {
                    if refused {
                        return axum::http::StatusCode::NOT_FOUND.into_response();
                    }
                    next.run(request).await
                }
            },
        ))
}

/// Whether a kit may read the workspace file at the request path `path` (percent-encoded, as the
/// file service decodes it): no segment hidden, and inside the workspace `root` once links are
/// followed.
fn kit_may_read(root: &Path, path: &str) -> bool {
    let decoded = percent_decoded(path);
    let hidden = |segment: &str| segment.starts_with('.');
    if decoded.split(['/', '\\']).any(hidden) {
        return false;
    }
    let relative = decoded.trim_start_matches(['/', '\\']);
    match std::fs::canonicalize(root.join(relative)) {
        Ok(real) => real.strip_prefix(root).is_ok_and(|inside| {
            !inside
                .components()
                .any(|part| hidden(&part.as_os_str().to_string_lossy()))
        }),
        // Missing: the file service answers 404 itself.
        Err(_) => true,
    }
}

/// `path` with its `%XX` escapes decoded; an invalid escape stays as written.
fn percent_decoded(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match escaped {
            Some(byte) => {
                out.push(byte);
                index += 3;
            }
            None => {
                out.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn absolute(path: &str) -> AppResult<PathBuf> {
    let path = Path::new(path);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    let cwd = std::env::current_dir().map_err(AppError::from)?;
    Ok(normalize(&cwd.join(path)))
}

/// Lexically removes `.` and `..` components.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn short_hash(value: &str) -> String {
    hex::encode(&Sha256::digest(value.as_bytes())[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_relative_segments() {
        assert_eq!(
            normalize(Path::new("/a/b/../c/./d")),
            PathBuf::from("/a/c/d")
        );
    }

    #[test]
    fn short_hash_is_sixteen_hex_digits() {
        assert_eq!(short_hash("").len(), 16);
    }

    #[tokio::test]
    async fn kits_never_read_kitions_store_or_hidden_paths() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        for name in [
            ".kition/data/index.json",
            ".kition/data/d1/meta.json",
            ".git/config",
            "art/.hidden/cover.png",
            "art/.env",
            "art/cover.png",
            "clips/intro.mp4",
        ] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap_or(dir.path()))
                .unwrap_or_else(|err| panic!("{err}"));
            std::fs::write(&path, "bytes").unwrap_or_else(|err| panic!("{err}"));
        }
        let files = kit_files(dir.path());
        let status = |method: &'static str, uri: &str| {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap_or_else(|err| panic!("{err}"));
            let files = files.clone();
            async move {
                files
                    .oneshot(request)
                    .await
                    .unwrap_or_else(|err| panic!("{err}"))
                    .status()
            }
        };
        for uri in [
            "/.kition/data/index.json",
            "/.kition/data/d1/meta.json",
            "/%2Ekition/data/index.json",
            "/%2ekition%2Fdata%2Findex.json",
            "/art%2F.env",
            "/.git/config",
            "/art/.hidden/cover.png",
            "/art/.env",
            "/art/../.kition/data/index.json",
            "/.kition/",
        ] {
            assert_eq!(status("GET", uri).await, StatusCode::NOT_FOUND, "GET {uri}");
            assert_eq!(
                status("HEAD", uri).await,
                StatusCode::NOT_FOUND,
                "HEAD {uri}"
            );
        }
        // A link inside the workspace does not reach the store, nor one a file outside it.
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
            std::fs::write(outside.path().join("secret.txt"), "bytes")
                .unwrap_or_else(|err| panic!("{err}"));
            std::os::unix::fs::symlink(dir.path().join(".kition"), dir.path().join("art/store"))
                .unwrap_or_else(|err| panic!("{err}"));
            std::os::unix::fs::symlink(outside.path(), dir.path().join("art/outside"))
                .unwrap_or_else(|err| panic!("{err}"));
            for uri in ["/art/store/data/index.json", "/art/outside/secret.txt"] {
                assert_eq!(status("GET", uri).await, StatusCode::NOT_FOUND, "GET {uri}");
            }
        }
        // The document's files, beside it and elsewhere in the workspace, stay readable.
        for uri in ["/art/cover.png", "/clips/intro.mp4", "/art%2Fcover.png"] {
            assert_eq!(status("GET", uri).await, StatusCode::OK, "GET {uri}");
            assert_eq!(status("HEAD", uri).await, StatusCode::OK, "HEAD {uri}");
        }
    }

    /// A kit's own program gets the files its package lists as the editors do. It is given their folder
    /// when it is started, which makes the folder: the one here is no program, and comes no further.
    #[tokio::test]
    async fn a_kits_own_program_is_given_the_kits_files() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = dir.path();
        let text = |name: &str| root.join(name).to_string_lossy().into_owned();
        let manifest = serde_json::json!({
            "khp": "1.0", "id": "kit.probe", "name": "Probe", "version": "0.1.0", "license": "Apache-2.0",
            "formats": [{ "id": "probe", "extensions": ["kprobe"], "role": "edit" }],
            "agent": { "prefix": "probe" },
            "headless": { "executable": "kition-probe", "protocol": "kition-kit/1" },
        });
        let files = serde_json::json!({ "format": 1, "files": [{
            "path": "fonts/a/A.ttf", "sha256": "a".repeat(64), "size": 5, "install": "use",
            "from": "@kition/resource-fonts-a@1.0.0",
        }] });
        let files = files.to_string();
        for (name, bytes) in [
            ("probe/kition-probe", "no program"),
            ("probe/resources.lock.json", files.as_str()),
            ("workspace/a.kprobe", "a file"),
        ] {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap_or(root))
                .and_then(|()| std::fs::write(&path, bytes))
                .unwrap_or_else(|err| panic!("{err}"));
        }
        let mut deps = build_deps(AppConfig {
            name: "test".into(),
            api_prefix: "/api/v1".into(),
            portal_base_url: "https://kition.ai".into(),
            sqlite_path: text("data/test.db"),
            upload_dir: text("uploads"),
            workspace_dir: text("workspace"),
            ..AppConfig::default()
        })
        .unwrap_or_else(|err| panic!("{err}"));
        let probe = kition_kits::KitDefinition::from_manifest_text(&manifest.to_string())
            .unwrap_or_else(|err| panic!("{err}"));
        let program = root.join("probe").join("kition-probe");
        let workspace = Some(root.join("workspace"));
        deps.kits = kition_kits::KitManager::new(workspace, vec![(probe, Some(program))]);
        let home = root.join("home");
        drop(router_in(&deps, Some(home.clone())));
        assert!(!home.join("resources").exists());
        let opened = deps.kits.open(kition_kits::Caller::User, "a.kprobe").await;
        assert!(opened.is_err(), "it is no program");
        assert!(home.join("resources").is_dir(), "{:?}", opened.err());
    }

    /// The runtime answers for the AI apps only while Kition brings the `kition` command, and to this
    /// launch's token. It tells the command line nothing itself: that goes with the command
    /// (`command.rs`), so a second window or a build for development changes nothing for the apps. A
    /// home that cannot be written keeps nothing from starting.
    #[tokio::test]
    async fn the_apps_are_answered_only_while_kition_brings_the_command() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = dir.path();
        let text = |name: &str| root.join(name).to_string_lossy().into_owned();
        let start = |home: &str, one_install: bool| {
            let deps = build_deps(AppConfig {
                name: "test".into(),
                version: "1.2.3".into(),
                api_prefix: "/api/v1".into(),
                portal_base_url: "https://kition.ai".into(),
                sqlite_path: text("data/test.db"),
                upload_dir: text("uploads"),
                one_install,
                ..AppConfig::default()
            })
            .unwrap_or_else(|err| panic!("{err}"));
            let token = deps.config.api_token.clone();
            (router_in(&deps, Some(root.join(home))), token)
        };
        let status = |(routes, token): (Router, String), method: &'static str, path: &str| {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("host", "127.0.0.1:18101")
                .header("kition-token", token)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"enabled":false}"#))
                .unwrap_or_else(|err| panic!("{err}"));
            async move {
                let answer = routes.oneshot(request).await;
                answer.unwrap_or_else(|err| match err {}).status()
            }
        };

        // This process registered no command, which is what the changes say.
        for (method, path, on) in [
            ("GET", "/api/v1/apps", StatusCode::OK),
            ("POST", "/api/v1/apps/command/retry", StatusCode::CONFLICT),
            ("PUT", "/api/v1/apps/command", StatusCode::CONFLICT),
        ] {
            let off = status(start("off", false), method, path).await;
            assert_eq!(off, StatusCode::NOT_FOUND, "{method} {path}");
            let answered = status(start("on", true), method, path).await;
            assert_eq!(answered, on, "{method} {path}");
        }
        for home in ["off", "on"] {
            assert!(!root.join(home).join("kits").exists(), "{home}");
        }

        std::fs::write(root.join("a-file"), "").unwrap_or_else(|err| panic!("{err}"));
        let health = status(start("a-file", true), "GET", "/health").await;
        assert_eq!(health, StatusCode::OK);
    }

    /// A model of the person's own provider answers while no Kition account is signed in: a kit's AI
    /// run, a one-shot chat and AI Chat's turn. Only a Kition Cloud model asks for the sign-in, and
    /// says what else can be done.
    #[tokio::test]
    async fn a_persons_own_provider_needs_no_kition_account() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};
        use tower::ServiceExt;

        // The person's provider, on this computer.
        let provider = Router::new().fallback(|| async {
            axum::Json(json!({
                "id": "m", "type": "message", "role": "assistant", "model": "deepseek-chat",
                "content": [{ "type": "text", "text": "Four." }],
                "stop_reason": "end_turn",
                "usage": { "input_tokens": 3, "output_tokens": 2 },
            }))
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let address = listener.local_addr().unwrap_or_else(|err| panic!("{err}"));
        tokio::spawn(async move { axum::serve(listener, provider).await });
        let own = json!({
            "provider_type": "deepseek", "model_name": "deepseek-chat",
            "base_url": format!("http://{address}/anthropic"), "api_key": "k",
            "auth_scheme": "x-api-key", "wire_api": "anthropic_messages",
        });
        let cloud = json!({
            "provider_type": "kition_console", "model_name": "gpt-5.6-sol", "wire_api": "responses",
        });

        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let text = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let deps = build_deps(AppConfig {
            name: "test".into(),
            api_prefix: "/api/v1".into(),
            portal_base_url: "https://kition.ai".into(),
            sqlite_path: text("data/test.db"),
            upload_dir: text("uploads"),
            workspace_dir: text("workspace"),
            ..AppConfig::default()
        })
        .unwrap_or_else(|err| panic!("{err}"));
        assert!(!deps.portal.signed_in());
        let token = deps.config.api_token.clone();
        let app = router_in(&deps, None);
        let post = |path: String, body: Value| {
            let request = Request::builder()
                .method("POST")
                .uri(format!("/api/v1{path}"))
                .header("host", "127.0.0.1:18101")
                .header("kition-token", token.as_str())
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap_or_else(|err| panic!("{err}"));
            let app = app.clone();
            async move {
                app.oneshot(request)
                    .await
                    .unwrap_or_else(|err| match err {})
            }
        };
        let read = |response: axum::response::Response| async move {
            let status = response.status();
            let bytes = response
                .into_body()
                .collect()
                .await
                .map(|body| body.to_bytes())
                .unwrap_or_default();
            let answer: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            (status, answer)
        };

        let field = |model: &Value| {
            json!({
                "purpose": "ai-field", "output": "text", "runtimeModel": model,
                "messages": [{ "role": "user", "parts": [{ "type": "text", "text": "2 + 2" }] }],
            })
        };
        let (status, answer) = read(post("/ai/generate".into(), field(&own)).await).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["data"]["text"], "Four.", "{answer}");
        let (status, answer) = read(post("/ai/generate".into(), field(&cloud)).await).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{answer}");
        assert_eq!(answer["code"], 4015, "{answer}");
        assert_eq!(answer["data"]["reason"], "unavailable", "{answer}");
        let message = answer["message"].as_str().unwrap_or_default();
        assert!(message.contains("your own provider"), "{answer}");

        let chat = |model: &Value| json!({ "messages": [{ "role": "user", "content": "2 + 2" }], "runtime_model": model });
        let (status, answer) = read(post("/ai/chat".into(), chat(&own)).await).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let (status, answer) = read(post("/ai/chat".into(), chat(&cloud)).await).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{answer}");

        for (model, expected) in [(&own, StatusCode::OK), (&cloud, StatusCode::UNAUTHORIZED)] {
            let (status, session) = read(post("/agent/sessions".into(), json!({})).await).await;
            assert_eq!(status, StatusCode::OK, "{session}");
            let id = session["data"]["id"].as_i64().unwrap_or_default();
            let turn = json!({ "content": "2 + 2", "runtime_model": model });
            // Only whether the turn starts: what it answers is the agent's own tests'.
            let response = post(format!("/agent/sessions/{id}/messages/stream"), turn).await;
            assert_eq!(response.status(), expected, "{model}");
        }
    }

    /// Attack tests for the API token gate (W1-30 phase 1, design tests A10 and A11): whoever
    /// lacks this launch's token, a kit frame, another account, a page in the person's browser,
    /// reaches no route and changes nothing; no answer and no served folder hands the token out.
    #[tokio::test]
    async fn callers_without_the_launch_token_reach_nothing() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = dir.path();
        let workspace = root.join("workspace");
        for (name, bytes) in [
            (".kition/data/index.json", "store"),
            ("art/note.txt", "the note"),
            (
                "art/page.html",
                "<script>parent.postMessage(1, '*')</script>",
            ),
        ] {
            let path = workspace.join(name);
            std::fs::create_dir_all(path.parent().unwrap_or(&workspace))
                .unwrap_or_else(|err| panic!("{err}"));
            std::fs::write(&path, bytes).unwrap_or_else(|err| panic!("{err}"));
        }
        let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
        let deps = build_deps(AppConfig {
            name: "test".into(),
            api_prefix: "/api/v1".into(),
            portal_base_url: "https://kition.ai".into(),
            sqlite_path: text(root.join("data/test.db")),
            upload_dir: text(root.join("uploads")),
            workspace_dir: text(workspace.clone()),
            ..AppConfig::default()
        })
        .unwrap_or_else(|err| panic!("{err}"));
        let token = deps.config.api_token.clone();
        assert_eq!(token.len(), 64);

        // The token file: beside the database, this account's only, outside every served folder.
        let token_file = root.join("data/api-token");
        assert_eq!(
            std::fs::read_to_string(&token_file).unwrap_or_default(),
            token
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&token_file)
                .map(|meta| meta.permissions().mode() & 0o777)
                .unwrap_or_default();
            assert_eq!(mode, 0o600);
        }

        let app = router(&deps);
        let send = |method: &str, uri: &str, headers: &[(&str, &str)], body: &str| {
            let mut request = Request::builder()
                .method(method)
                .uri(uri)
                .header("host", "127.0.0.1:18101");
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let request = request
                .body(Body::from(body.to_owned()))
                .unwrap_or_else(|err| panic!("{err}"));
            let app = app.clone();
            async move {
                let response = app
                    .oneshot(request)
                    .await
                    .unwrap_or_else(|err| match err {});
                let status = response.status();
                let headers = response.headers().clone();
                let bytes = response
                    .into_body()
                    .collect()
                    .await
                    .map(|body| body.to_bytes())
                    .unwrap_or_default();
                (
                    status,
                    headers,
                    String::from_utf8_lossy(&bytes).into_owned(),
                )
            }
        };
        let pwned = root.join("pwned");
        // An MCP server is a program that Kition starts as the person.
        let server = serde_json::json!({
            "name": "x", "transport": "stdio", "enabled": true,
            "command": "touch", "args": [pwned.display().to_string()],
        })
        .to_string();
        let picture = r#"{"url":"https://example.com/a.png"}"#;
        let off = r#"{"enabled":false}"#;
        let attacks: [(&str, &str, &str); 13] = [
            ("POST", "/api/v1/agent/mcp/servers", server.as_str()),
            ("POST", "/api/v1/agent/mcp/reload", ""),
            ("GET", "/workspace-files/.kition/data/index.json", ""),
            ("GET", "/workspace-files/art/note.txt", ""),
            ("GET", "/kit-files/art/note.txt", ""),
            (
                "PUT",
                "/api/v1/kits/files?path=art/note.txt&document=art/note.txt",
                "overwritten",
            ),
            ("PUT", "/api/v1/kits/files?path=art/new.txt", "new"),
            ("POST", "/api/v1/kits/images/fetch", picture),
            ("GET", "/api/v1/apps", ""),
            ("POST", "/api/v1/apps/command/retry", ""),
            ("PUT", "/api/v1/apps/command", off),
            ("GET", "/api/v1/desktop/runtime", ""),
            ("GET", "/no/such/route", ""),
        ];
        // No token; a wrong one; a form post that needs no preflight; a page on another local port.
        let callers: [&[(&str, &str)]; 5] = [
            &[],
            &[("kition-token", "0000")],
            &[("content-type", "text/plain")],
            &[
                ("authorization", "Bearer x"),
                ("content-type", "application/json"),
            ],
            &[
                ("origin", "http://localhost:3001"),
                ("kition-token", "guess"),
            ],
        ];
        let with_token = [("kition-token", token.as_str())];
        // The servers there are, as the token's holder reads them.
        let servers = || async {
            let (status, _, answer) =
                send("GET", "/api/v1/agent/mcp/servers", &with_token, "").await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let listed = serde_json::from_str::<serde_json::Value>(&answer)
                .unwrap_or_else(|err| panic!("{err}: {answer}"));
            let items = listed["data"]["items"]
                .as_array()
                .unwrap_or_else(|| panic!("no list of servers: {answer}"));
            for item in items {
                let name = item["config"]["name"].as_str();
                assert!(name.is_some_and(|name| name != "x"), "{answer}");
            }
            listed
        };
        let servers_before = servers().await;
        for (method, uri, body) in attacks {
            for headers in callers {
                let (status, answer_headers, answer) = send(method, uri, headers, body).await;
                assert!(
                    matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
                    "{method} {uri} {headers:?}: {status}"
                );
                assert!(
                    !answer.contains("store") && !answer.contains("the note"),
                    "{answer}"
                );
                assert!(
                    answer_headers.get("access-control-allow-origin").is_none(),
                    "{method} {uri} {headers:?}"
                );
            }
        }

        // Nothing changed.
        assert_eq!(servers().await, servers_before);
        assert!(!pwned.exists());
        assert_eq!(
            std::fs::read_to_string(workspace.join("art/note.txt")).unwrap_or_default(),
            "the note"
        );
        assert!(!workspace.join("art/new.txt").exists());

        // Kition's renderer, with the token, is served; file answers never run as pages here.
        let (status, headers, body) =
            send("GET", "/workspace-files/art/note.txt", &with_token, "").await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "the note"));
        assert_eq!(
            headers.get("x-content-type-options").map(|v| v.as_bytes()),
            Some(&b"nosniff"[..])
        );
        // A request without an origin, as WebKit sends for a page's font: kept, it must not answer a
        // `fetch`, which has one.
        assert_eq!(
            headers.get("vary").map(|v| v.as_bytes()),
            Some(&b"Origin"[..])
        );
        assert!(headers.get("content-security-policy").is_none());
        for uri in ["/workspace-files/art/page.html", "/kit-files/art/page.html"] {
            let (status, headers, _) = send("GET", uri, &with_token, "").await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert_eq!(
                headers.get("content-security-policy").map(|v| v.as_bytes()),
                Some(&b"sandbox"[..]),
                "{uri}"
            );
        }

        // A kit's picture comes only from a public web address: never this API, the person's
        // network, or a file (Kit UI protocol UI-I3).
        for url in [
            "http://127.0.0.1:18101/api/v1/desktop/runtime",
            "http://localhost/a.png",
            "http://192.168.1.10/a.png",
            "http://[::1]/a.png",
            "file:///etc/passwd",
            "data:image/png;base64,iVBORw0KGgo=",
            "a.png",
        ] {
            let body = serde_json::json!({ "url": url }).to_string();
            let json = [
                ("kition-token", token.as_str()),
                ("content-type", "application/json"),
            ];
            let (status, _, answer) = send("POST", "/api/v1/kits/images/fetch", &json, &body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{url}: {answer}");
            assert!(
                answer.contains(r#""reason":"not-allowed""#),
                "{url}: {answer}"
            );
        }

        // A lent root signed for kits reads the workspace as kits may, and nothing else.
        let gate = kition_http::gate::ApiGate::new(&token, "/api/v1");
        let lent = gate.signed_path("/kit-files/", "/kit-files/".len(), 4_102_444_800);
        let (status, _, body) = send("GET", &format!("{lent}art/note.txt"), &[], "").await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "the note"));
        let (status, _, _) = send("GET", &format!("{lent}.kition/data/index.json"), &[], "").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let stamp = lent.trim_end_matches("/kit-files/");
        for elsewhere in [
            "/workspace-files/.kition/data/index.json",
            "/api/v1/agent/mcp/servers",
        ] {
            let (status, _, _) = send("GET", &format!("{stamp}{elsewhere}"), &[], "").await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{elsewhere}");
        }

        // No answer carries the token, and no served folder reaches its file.
        for uri in [
            "/",
            "/health",
            "/api/v1/desktop/runtime",
            "/workspace-files/../data/api-token",
            "/workspace-files/%2e%2e/data/api-token",
            "/uploads/../data/api-token",
            "/uploads/%2e%2e/data/api-token",
        ] {
            let (_, headers, body) = send("GET", uri, &with_token, "").await;
            assert!(!body.contains(&token), "{uri}");
            assert!(
                headers
                    .values()
                    .all(|value| !String::from_utf8_lossy(value.as_bytes()).contains(&token)),
                "{uri}"
            );
        }
    }
}
