//! `GET /kit-resources/<kind>/<sha256>.<extension>`: the fonts and other files the kits bring, which are
//! in no kit's package or engine (kition-sdk, "Kit resources"). Each kit's `resources.lock.json` lists
//! its own; a machine keeps each once, by its kind and content, in `~/.kition/resources/`, which the
//! `kition` command line uses too. One that is not there is taken from what this Kition was installed with, else
//! downloaded from the npm package its lock names; the request is answered once it is there. A folder that
//! takes nothing (a full disk) keeps no file of the installation from the page.
//!
//! - `200`: the file. It never changes under its name.
//! - `404`: no kit of this build lists it.
//! - `503`: it cannot be had now, with why as text. Asking again later tries again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path as Name, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use kition_resources::registry::Registries;
use kition_resources::{
    Brought, FILE_NAME, Fetches, Folder, Given, Install, Lock, LockedFile, Npm, Source,
    State as Standing,
};
use tower_http::services::ServeFile;

/// Reads a file of the kit packages this build ships by its path among them
/// (`note-ui/resources.lock.json`, `resources/fonts/<sha256>.ttf`); `None` when there is none.
pub type KitPackages = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

static PACKAGES: OnceLock<KitPackages> = OnceLock::new();

/// The kit packages of the process that embeds the runtime: the desktop shell serves them from its own
/// assets. Registered once, before the runtime starts.
pub fn register_kit_packages(packages: KitPackages) {
    if PACKAGES.set(packages).is_err() {
        tracing::warn!("the kit packages were registered twice; the first stay");
    }
}

/// The packages in `dir` (`public/kits`) when a folder is configured, else the registered ones.
fn packages_of(dir: &str) -> KitPackages {
    if dir.trim().is_empty() {
        return PACKAGES
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(|_| None));
    }
    let dir = PathBuf::from(dir.trim());
    Arc::new(move |path| std::fs::read(dir.join(path)).ok())
}

/// The shared files each of `kits` (`note`) lists, in `dir` or in the registered packages when it is
/// empty; a kit that lists none is left out.
pub(crate) fn locks_in(kits: &[String], dir: &str) -> Vec<(String, Lock)> {
    locks_of(kits, &packages_of(dir))
}

fn locks_of(kits: &[String], packages: &KitPackages) -> Vec<(String, Lock)> {
    kits.iter()
        .filter_map(|kit| {
            let text = String::from_utf8(packages(&format!("{kit}-ui/{FILE_NAME}"))?).ok()?;
            match Lock::parse(&text) {
                Ok(lock) => Some((kit.clone(), lock)),
                Err(why) => {
                    tracing::warn!(%kit, %why, "a kit's resources.lock.json that cannot be read");
                    None
                }
            }
        })
        .collect()
}

/// How long a request waits for a file on its way.
const WAIT: Duration = Duration::from_secs(300);

/// What the kits of this build may ask for, and how a file of it is got.
#[derive(Clone)]
pub struct KitResources(Arc<Inner>);

struct Inner {
    lock: Lock,
    fetches: Fetches,
}

impl KitResources {
    /// For the kits `kits` (`note`) of `packages_dir`, or of the registered packages when it is empty;
    /// the files are kept under `home` (`~/.kition`).
    pub fn new(kits: &[String], packages_dir: &str, home: &Path) -> Self {
        let npm = Npm(Registries::from_env(std::env::home_dir().as_deref()));
        Self::over(kits, &packages_of(packages_dir), home, npm)
    }

    fn over(kits: &[String], packages: &KitPackages, home: &Path, then: impl Source) -> Self {
        let lock = merged(locks_of(kits, packages).into_iter().map(|(_, lock)| lock));
        let (packages, kits) = (Arc::clone(packages), kits.to_vec());
        // A package built here has its files in it; the published ones share a folder.
        let read = move |file: &LockedFile| {
            let name = file.name();
            packages(&format!("resources/{name}")).or_else(|| {
                kits.iter()
                    .find_map(|kit| packages(&format!("{kit}-ui/resources/{name}")))
            })
        };
        let fetches = Fetches::new(
            Folder::new(home.join("resources")),
            home.join("tmp"),
            Brought { read, then },
        );
        Self(Arc::new(Inner { lock, fetches }))
    }

    /// How the files are got, for the kits' programs too.
    pub fn fetches(&self) -> Fetches {
        self.0.fetches.clone()
    }

    /// The router of the files; mount it at `/kit-resources`.
    pub fn router(self) -> Router {
        Router::new()
            .route("/{kind}/{file}", get(serve))
            .with_state(self)
    }
}

/// `~/.kition`, or the folder `KITION_HOME` names, as the `kition` command line finds it; the full
/// path, for other programs are given paths in it.
pub fn default_home() -> Option<PathBuf> {
    std::env::var_os("KITION_HOME")
        .filter(|home| !home.is_empty())
        .map(|home| std::path::absolute(&home).unwrap_or_else(|_| PathBuf::from(home)))
        .or_else(|| Some(std::env::home_dir()?.join(".kition")))
}

/// One lock of all: a file several kits list is one, and comes with the kits when it does with any.
fn merged(locks: impl IntoIterator<Item = Lock>) -> Lock {
    let mut files: BTreeMap<String, LockedFile> = BTreeMap::new();
    for file in locks.into_iter().flat_map(|lock| lock.files) {
        let install = file.install;
        let kept = files.entry(file.name()).or_insert(file);
        if install == Install::Kit {
            kept.install = install;
        }
    }
    Lock {
        format: kition_resources::FORMAT,
        files: files.into_values().collect(),
    }
}

async fn serve(
    State(resources): State<KitResources>,
    Name((kind, file)): Name<(String, String)>,
    request: Request,
) -> Response {
    let name = format!("{kind}/{file}");
    let asked = name.clone();
    let found = tokio::task::spawn_blocking(move || {
        let Inner { lock, fetches } = &*resources.0;
        fetches.give(lock, &asked, WAIT)
    })
    .await;
    let path = match found {
        Ok(Ok(Given::File(path))) => path,
        Ok(Ok(Given::Bytes(bytes))) => return given(&name, bytes),
        Ok(Err(Standing::Unlisted)) => return StatusCode::NOT_FOUND.into_response(),
        Ok(Err(Standing::Unavailable(why))) => return unavailable(why),
        Ok(Err(_)) => return unavailable("it is still on its way".to_owned()),
        Err(error) => return unavailable(error.to_string()),
    };
    match ServeFile::new(path).try_call(request).await {
        Ok(mut answer) => {
            if answer.status().is_success() {
                answer
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static(KEPT));
            }
            answer.into_response()
        }
        Err(error) => unavailable(error.to_string()),
    }
}

/// A file is another one under another name.
const KEPT: &str = "private, max-age=31536000, immutable";

/// The bytes of the file `name`, which is in no folder.
fn given(name: &str, bytes: Vec<u8>) -> Response {
    let kind = mime_guess::from_path(name).first_or_octet_stream();
    let kind = HeaderValue::from_str(kind.as_ref())
        .unwrap_or(HeaderValue::from_static("application/octet-stream"));
    let kept = HeaderValue::from_static(KEPT);
    let headers = [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, kept)];
    (headers, bytes).into_response()
}

fn unavailable(why: String) -> Response {
    tracing::warn!(%why, "a kit's resource cannot be had now");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CACHE_CONTROL, "no-store")],
        why,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;
    use kition_resources::sha256_of;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tower::ServiceExt;

    /// A registry that has "face b" alone, and counts what it is asked.
    struct Registry(Arc<AtomicUsize>);

    impl Source for Registry {
        fn get(
            &self,
            from: &str,
            files: &[LockedFile],
            into: &Path,
            _checked: &dyn Fn(&LockedFile, &Path) -> bool,
        ) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::Relaxed);
            for file in files {
                if !file.path.ends_with("b.ttf") {
                    return Err(format!("{from} could not be downloaded"));
                }
                std::fs::write(into.join(&file.sha256), b"face b")
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        }
    }

    fn lock(files: &[(&str, &[u8], &str)]) -> Vec<u8> {
        let files: Vec<_> = files
            .iter()
            .map(|(path, bytes, install)| {
                serde_json::json!({
                    "path": format!("fonts/face/{path}"), "sha256": sha256_of(bytes), "size": bytes.len(), "install": install,
                    "from": format!("@kition/resource-fonts-{}@1.0.0", path.trim_end_matches(".ttf")),
                })
            })
            .collect();
        serde_json::json!({ "format": 1, "files": files })
            .to_string()
            .into_bytes()
    }

    fn name(bytes: &[u8]) -> String {
        format!("fonts/{}.ttf", sha256_of(bytes))
    }

    async fn ask(router: &Router, name: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let request = Request::get(format!("/{name}"))
            .body(axum::body::Body::empty())
            .unwrap_or_else(|error| panic!("{error}"));
        let answer = router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        let (parts, body) = answer.into_parts();
        (
            parts.status,
            parts.headers,
            body.collect()
                .await
                .unwrap_or_else(|error| panic!("{error}"))
                .to_bytes()
                .to_vec(),
        )
    }

    /// A full disk, or a home nobody may write: a file of the installation needs no folder.
    #[tokio::test]
    async fn a_folder_that_takes_nothing_keeps_no_file_of_the_installation_from_a_page() {
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(home.path().join("resources"), "no folder")
            .unwrap_or_else(|error| panic!("{error}"));
        let packages: KitPackages = Arc::new(|path| match path {
            "note-ui/resources.lock.json" => Some(lock(&[
                ("a.ttf", b"face a", "use"),
                ("b.ttf", b"face b", "use"),
            ])),
            path if *path == format!("resources/{}", name(b"face a")) => Some(b"face a".to_vec()),
            _ => None,
        });
        let registry = Registry(Arc::default());
        let router =
            KitResources::over(&["note".to_owned()], &packages, home.path(), registry).router();
        let (status, headers, body) = ask(&router, &name(b"face a")).await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"face a"[..]));
        assert_eq!(headers[header::CONTENT_TYPE], "font/ttf");
        assert_eq!(headers[header::CACHE_CONTROL], KEPT);
        let (status, _, _) = ask(&router, &name(b"face b")).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn a_page_gets_what_its_kits_list_from_the_installation_or_the_registry_and_nothing_else()
    {
        let home = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let shipped: HashMap<String, Vec<u8>> = [
            (
                "note-ui/resources.lock.json".to_owned(),
                lock(&[("a.ttf", b"face a", "use")]),
            ),
            (
                "slide-ui/resources.lock.json".to_owned(),
                lock(&[
                    ("a.ttf", b"face a", "kit"),
                    ("b.ttf", b"face b", "use"),
                    ("c.ttf", b"face c", "use"),
                ]),
            ),
            (
                "broken-ui/resources.lock.json".to_owned(),
                b"<html>".to_vec(),
            ),
            (format!("resources/{}", name(b"face a")), b"face a".to_vec()),
        ]
        .into();
        let packages: KitPackages = Arc::new(move |path| shipped.get(path).cloned());
        let asked = Arc::new(AtomicUsize::new(0));
        let kits = ["note", "slide", "broken", "old"].map(str::to_owned);
        let resources =
            KitResources::over(&kits, &packages, home.path(), Registry(Arc::clone(&asked)));
        assert_eq!(
            resources.0.lock.files.len(),
            3,
            "a file two kits list is one"
        );
        let shared = resources
            .0
            .lock
            .files
            .iter()
            .find(|file| file.path == "fonts/face/a.ttf")
            .unwrap_or_else(|| panic!("the lock has no fonts/face/a.ttf"));
        assert_eq!(shared.install, Install::Kit);
        let router = resources.router();

        let (status, headers, body) = ask(&router, &name(b"face a")).await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"face a"[..]));
        assert_eq!(headers[header::CONTENT_TYPE], "font/ttf");
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap_or_else(|error| panic!("{error}"))
                .contains("immutable")
        );
        assert_eq!(
            asked.load(Ordering::Relaxed),
            0,
            "it was installed with Kition"
        );

        let (status, _, body) = ask(&router, &name(b"face b")).await;
        assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"face b"[..]));
        assert_eq!(ask(&router, &name(b"face b")).await.0, StatusCode::OK);
        assert_eq!(asked.load(Ordering::Relaxed), 1, "downloaded once");
        assert!(
            home.path()
                .join("resources")
                .join(name(b"face b"))
                .is_file(),
            "kept for the next time"
        );

        let (status, headers, body) = ask(&router, &name(b"face c")).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(String::from_utf8_lossy(&body).contains("could not be downloaded"));

        for unlisted in [
            name(b"another"),
            "resources.lock.json".to_owned(),
            "%2e%2e%2fx.ttf".to_owned(),
            "fonts/%2e%2e%2fx.ttf".to_owned(),
            format!("other/{}.ttf", sha256_of(b"face a")),
        ] {
            assert_eq!(
                ask(&router, &unlisted).await.0,
                StatusCode::NOT_FOUND,
                "{unlisted}"
            );
        }
    }
}
