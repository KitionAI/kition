//! The Kition desktop shell: a Tauri app that hosts the renderer, supervises
//! the local runtime, and exposes `window.kitionDesktop` through commands.

mod app_focus;
mod bootstrap;
mod clipboard_pictures;
mod command;
mod commands;
mod copied_files;
mod desktop;
mod desktop_state;
#[cfg(target_os = "macos")]
mod edit_menu;
mod env;
mod external;
mod feedback;
mod images;
mod kit_files;
mod mail;
mod menu;
mod open_files;
// The tests run on every Unix; the menu that lists the windows is macOS's.
#[cfg(any(target_os = "macos", all(test, unix)))]
mod open_windows;
mod originals;
mod pdf;
mod policy;
#[cfg(any(windows, test))]
mod powershell;
mod printing;
mod proxy;
mod quit;
mod request;
mod scanning;
mod secure_store;
mod signing;
mod supervisor;
mod transfers;
mod updates;
// The other systems ask the person themselves.
#[cfg(any(target_os = "linux", test))]
mod web_permissions;
mod window;
#[cfg(target_os = "macos")]
mod window_menu;
mod workspace;
mod workspace_window;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, RunEvent};
use tauri_plugin_opener::OpenerExt;

use crate::desktop::{Desktop, MAIN_WINDOW};
use crate::env::{DesktopEnv, env_value};
use crate::updates::UpdateManager;

static CLEANED_UP: AtomicBool = AtomicBool::new(false);
/// The Help menu's star prompt answers still being stored: quitting waits for them.
static STAR_ANSWERS: Unfinished = Unfinished::new();

/// Work started off the main thread that must end before the app quits.
struct Unfinished(Mutex<Vec<JoinHandle<()>>>);

impl Unfinished {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn track(&self, task: JoinHandle<()>) {
        let mut tasks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        tasks.retain(|task| !task.inner().is_finished());
        tasks.push(task);
    }

    /// Waits until every task tracked so far has ended.
    async fn finish(&self) {
        let tasks = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        for task in tasks {
            if let Err(error) = task.await {
                eprintln!("{error}");
            }
        }
    }
}

fn on_second_instance(app: &AppHandle, argv: Vec<String>) {
    if let Some(path) = workspace_window::read_request(&argv) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let desktop = app.state::<Desktop>();
            if path != desktop.active_workspace() {
                if let Err(error) = desktop.apply_active_vault(&app, &path).await {
                    eprintln!("failed to focus workspace window: {error}");
                    return;
                }
                if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                    let _ = window.reload();
                }
            }
            window::show_main(&app);
        });
        return;
    }
    open_files::receive(app, open_files::arguments(&argv));
}

/// "Star Kition on GitHub" opened the page: the shell stores the star
/// prompt's answer itself (no window may be open to do it), then tells the
/// windows of this process, which read it again.
fn answer_star_prompt(app: &AppHandle, action: &'static str) {
    let app = app.clone();
    let data_dir = app.state::<Desktop>().shared_data_dir.clone();
    STAR_ANSWERS.track(tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = desktop_state::complete_star_prompt(&data_dir) {
            eprintln!("{error}");
        }
        menu::emit_renderer_action(&app, action);
    }));
}

fn on_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
    #[cfg(target_os = "macos")]
    if window_menu::choose(app, event.id().as_ref()) {
        return;
    }
    match menu::action(&event) {
        Some(menu::MenuAction::Renderer(menu::QUIT)) => quit::ask(app),
        // A Help row with no window open: the window opens, and its page takes the row once it runs.
        Some(menu::MenuAction::Renderer(action))
            if menu::opens_window(action) && app.get_webview_window(MAIN_WINDOW).is_none() =>
        {
            menu::wait_for_window(action);
            window::show_main(app);
        }
        #[cfg(target_os = "macos")]
        Some(menu::MenuAction::Renderer(action)) if edit_menu::run(app, action) => {}
        Some(menu::MenuAction::Renderer(action)) => menu::emit_renderer_action(app, action),
        Some(menu::MenuAction::Window(action)) => {
            if let Err(error) = window::window_action(app, &action) {
                eprintln!("{error}");
            }
        }
        Some(menu::MenuAction::External(url)) => match app.opener().open_url(url, None::<&str>) {
            Ok(()) => {
                if let Some(action) = menu::renderer_follow_up(&event) {
                    answer_star_prompt(app, action);
                }
            }
            Err(error) => eprintln!("{error}"),
        },
        None => {}
    }
}

/// The `kit.json` of each kit package bundled with the renderer (`kits/<kit>-ui/kit.json`).
/// `iter` names the assets but yields them as stored, compressed in a release build; `get`
/// answers them as served.
fn kit_manifests<R: tauri::Runtime>(assets: tauri::AssetResolver<R>) -> Vec<String> {
    let paths: Vec<String> = assets.iter().map(|(path, _)| path.into_owned()).collect();
    bundled_kit_manifests(paths, |path| {
        assets.get(path.to_owned()).map(|asset| asset.bytes)
    })
}

/// The manifests among the asset `paths`, in path order, each read with `read`.
fn bundled_kit_manifests(
    paths: impl IntoIterator<Item = String>,
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> Vec<String> {
    let mut paths: Vec<String> = paths
        .into_iter()
        .filter(|path| {
            let path = path.trim_start_matches('/');
            path.starts_with("kits/")
                && path.ends_with("-ui/kit.json")
                && path.matches('/').count() == 2
        })
        .collect();
    paths.sort();
    paths
        .iter()
        .filter_map(|path| match read(path).map(String::from_utf8) {
            Some(Ok(text)) => Some(text),
            _ => {
                tracing::warn!(%path, "a bundled kit manifest that cannot be read");
                None
            }
        })
        .collect()
}

/// Reads a file of the bundled kit packages by its path under `kits/`, for the runtime. Only one that
/// is there: the resolver answers any other path with the app's page.
fn kit_packages<R: tauri::Runtime>(assets: tauri::AssetResolver<R>) -> kition_api::KitPackages {
    let bundled: std::collections::HashMap<String, String> = assets
        .iter()
        .filter_map(|(path, _)| {
            let file = path.trim_start_matches('/').strip_prefix("kits/")?;
            Some((file.to_owned(), path.to_string()))
        })
        .collect();
    std::sync::Arc::new(move |path| {
        let asset = assets.get(bundled.get(path)?.clone())?;
        Some(asset.bytes)
    })
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    // A browser sign-in brings this window to the front (the runtime serves its callback).
    kition_desktop::register_app_focus(std::sync::Arc::new(app_focus::WindowFocus(handle.clone())));
    #[cfg(target_os = "macos")]
    app_focus::claim_url_scheme(&app.config().identifier);
    if let Some(menu) = menu::build(&handle)? {
        app.set_menu(menu)?;
    }
    app.on_menu_event(on_menu_event);
    #[cfg(target_os = "macos")]
    {
        window_menu::start(&handle);
        quit::take_questions(&handle);
    }

    let desktop = app.state::<Desktop>();
    // `tauri dev` serves the renderer from the dev server, an origin the runtime must allow.
    desktop.supervisor.set_dev_origin(
        app.config()
            .build
            .dev_url
            .as_ref()
            .filter(|_| tauri::is_dev())
            .map(|url| url.origin().ascii_serialization()),
    );
    let manifests = kit_manifests(app.asset_resolver());
    // What a kit's files are (the workspace's file list) comes from the same manifests. A
    // development build bundles no kit package: its kits are in this checkout's `public/kits`.
    if manifests.is_empty() && cfg!(debug_assertions) {
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../public/kits"));
        workspace::formats::install_kits(&workspace::formats::manifests_in(dir));
        kition_api::register_kit_packages(std::sync::Arc::new(move |path| {
            std::fs::read(dir.join(path)).ok()
        }));
    } else {
        workspace::formats::install_kits(&manifests);
        kition_api::register_kit_packages(kit_packages(app.asset_resolver()));
    }
    let is_workspace_window = desktop.workspace_window_request.is_some();
    command::start(app.package_info(), &manifests, is_workspace_window);
    desktop.supervisor.set_kit_manifests(manifests);
    desktop.restore_workspace();
    // A Kition that takes the store lock over, or loses it, tells the renderer.
    let notices = handle.clone();
    desktop.store_locks.on_change(move |status| {
        let _ = notices.emit_to(
            desktop::MAIN_WINDOW,
            desktop::DOCUMENT_STORE_ACCESS_EVENT,
            status,
        );
    });
    app.state::<UpdateManager>().set_proxy(
        desktop
            .proxy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_url(),
    );

    if !is_workspace_window {
        use tauri_plugin_deep_link::DeepLinkExt;
        #[cfg(any(windows, target_os = "linux"))]
        if let Err(error) = app.deep_link().register_all() {
            eprintln!("failed to register the kition:// link handler: {error}");
        }
        let links = handle.clone();
        app.deep_link().on_open_url(move |event| {
            if event.urls().iter().any(|url| url.scheme() == "kition") {
                window::show_main(&links);
            }
        });
    }

    tauri::async_runtime::spawn(async move {
        let desktop = handle.state::<Desktop>();
        if let Err(error) = desktop.supervisor.start().await {
            eprintln!("failed to start the Kition runtime: {error}");
        }
        if let Err(error) = window::create_main(&handle) {
            eprintln!("failed to create the main window: {error}");
        }
        handle.state::<open_files::OpenFiles>().window_ready();
        desktop.start_watcher(&handle);
        if !is_workspace_window {
            UpdateManager::start(handle.clone());
        }
    });
    Ok(())
}

fn on_exit_requested(app: &AppHandle, code: Option<i32>, api: &tauri::ExitRequestApi) {
    let is_workspace_window = app.state::<Desktop>().workspace_window_request.is_some();
    // Closing the last window keeps the app running on macOS.
    if code.is_none() && cfg!(target_os = "macos") && !is_workspace_window {
        api.prevent_exit();
        return;
    }
    if CLEANED_UP.load(Ordering::SeqCst) {
        return;
    }
    api.prevent_exit();
    if !quit::QUIT.begins() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Desktop>();
        if !desktop.supervisor.saves_end().await {
            stay_for_a_save(&app);
            return;
        }
        desktop.stop_watcher();
        #[cfg(target_os = "macos")]
        window_menu::leave(&app);
        desktop.supervisor.stop().await;
        // Another Kition writes the documents' data only once this one no longer does.
        desktop.store_locks.release();
        // A star prompt answer the Help menu is still storing (it may wait for another
        // process's lock) is stored before the app quits.
        STAR_ANSWERS.finish().await;
        CLEANED_UP.store(true, Ordering::SeqCst);
        // The system that asked Kition to quit ends it once it has its answer.
        if !quit::QUIT.ended(&app) {
            app.exit(code.unwrap_or(0));
        }
    });
}

/// A file is still being written after all the time Kition gives it: Kition stays open, and its
/// page says why.
fn stay_for_a_save(app: &AppHandle) {
    tracing::warn!("Kition stays open: a file is still being saved");
    quit::QUIT.stays(app);
    if app.get_webview_window(MAIN_WINDOW).is_some() {
        menu::emit_renderer_action(app, menu::STILL_SAVING);
    } else {
        menu::wait_for_window(menu::STILL_SAVING);
    }
    let app = app.clone();
    let _ = app
        .clone()
        .run_on_main_thread(move || window::show_main(&app));
}

/// Points every HTTP client in the process at the user's proxy. This runs
/// before any other thread starts, so changing the environment is safe.
fn apply_proxy_environment(desktop: &Desktop) {
    let overrides = desktop
        .proxy
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .env_overrides();
    for (key, value) in overrides {
        // SAFETY: called on the main thread before Tauri or the runtime spawn
        // any threads that could read the environment concurrently.
        unsafe {
            if value.is_empty() {
                std::env::remove_var(key);
            } else {
                std::env::set_var(key, value);
            }
        }
    }
}

/// Gives the process a text encoding when it was started without one, for the programs Kition starts:
/// the terminal's agents, the commands an agent runs, MCP servers. Runs where
/// `apply_proxy_environment` does.
fn apply_locale_environment() {
    if let Some((key, value)) = kition_desktop::locale::utf8_locale(env_value) {
        // SAFETY: called on the main thread before Tauri or the runtime spawn
        // any threads that could read the environment concurrently.
        unsafe { std::env::set_var(key, value) };
    }
}

/// Runtime and shell logs go to `desktop-api.log` and stderr.
fn init_logging(log_file: &std::path::Path) {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let filter = tracing_subscriber::EnvFilter::try_from_env("KITION_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let file = log_file
        .parent()
        .map(std::fs::create_dir_all)
        .and_then(|_| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_file)
                .ok()
        });
    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr));
    let initialized = match file {
        Some(file) => registry
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(std::sync::Mutex::new(file)),
            )
            .try_init(),
        None => registry.try_init(),
    };
    if let Err(error) = initialized {
        eprintln!("logging is unavailable: {error}");
    }
}

/// The app as it was built: its settings and all of its page.
fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    if command::flagged(&args, context) {
        return;
    }
    let context = context();
    // The app session begins with the process (or is the opener's, for a workspace window).
    desktop_state::session();
    let workspace_request = workspace_window::read_request(&args);
    let env = match DesktopEnv::resolve(&args) {
        Ok(env) => env,
        Err(error) => {
            eprintln!("failed to prepare the Kition data directory: {error}");
            std::process::exit(1);
        }
    };
    let shared_data_dir = match env_value("KITION_DESKTOP_SHARED_DATA_DIR") {
        value if !value.is_empty() => PathBuf::from(value),
        _ => env.data_dir.clone(),
    };
    let is_workspace_window = workspace_request.is_some();
    let app_version = context.package_info().version.to_string();
    let desktop = Desktop::new(env, shared_data_dir, workspace_request, &app_version);
    apply_proxy_environment(&desktop);
    apply_locale_environment();
    init_logging(&desktop.env().log_file);

    let pending = open_files::OpenFiles::default();
    if !is_workspace_window {
        pending.enqueue(open_files::arguments(&args));
    }
    let mut builder = tauri::Builder::default();
    if !is_workspace_window {
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
                on_second_instance(app, argv)
            }))
            .plugin(tauri_plugin_deep_link::init());
    }
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(desktop)
        .manage(pending)
        .manage(UpdateManager::default())
        .invoke_handler(tauri::generate_handler![
            commands::desktop_info,
            commands::backend_status,
            commands::retry_backend_start,
            commands::open_external_url,
            commands::show_notification,
            commands::window_action,
            quit::answer_quit,
            quit::quit_page_runs,
            commands::open_runtime_path,
            commands::bootstrap_status,
            commands::read_desktop_state,
            commands::update_desktop_state,
            commands::desktop_session,
            commands::submit_feedback,
            menu::set_save_as_enabled,
            menu::set_menu_labels,
            menu::take_menu_action,
            commands::local_display_name,
            commands::print_pdf,
            printing::list_printers,
            printing::printer_options,
            printing::submit_print_job,
            signing::list_signing_identities,
            signing::sign_digest,
            mail::send_mail,
            policy::read_kit_policy,
            scanning::list_scanners,
            scanning::scan_images,
            commands::copy_image,
            commands::copied_image_files,
            commands::clipboard_pictures,
            commands::list_workspace_documents,
            commands::read_workspace_document,
            commands::write_workspace_document,
            commands::read_document_store,
            commands::read_document_comments,
            commands::write_document_store,
            commands::delete_document_store,
            commands::read_document_index,
            commands::write_document_index,
            commands::recognize_document,
            commands::document_paths_exist,
            commands::read_document_history,
            commands::list_kit_checkpoints,
            commands::find_kit_checkpoint,
            commands::update_kit_checkpoint,
            commands::delete_kit_checkpoint,
            commands::read_kit_checkpoint,
            commands::compare_document_states,
            commands::put_asset,
            commands::get_asset,
            commands::send_workspace_copy,
            commands::unpack_workspace_package,
            commands::read_view_state,
            commands::write_view_state,
            commands::document_store_status,
            commands::create_workspace_document,
            commands::create_workspace_folder,
            commands::move_workspace_document,
            commands::move_workspace_folder,
            commands::renew_workspace_document,
            commands::delete_workspace_document,
            commands::count_workspace_folder_files,
            commands::delete_workspace_folder,
            commands::open_workspace_file,
            open_files::take_open_files,
            open_files::read_external_file,
            open_files::stamp_external_file,
            open_files::write_external_file,
            originals::list_file_originals,
            originals::copy_file_original,
            open_files::forget_external_file,
            commands::import_workspace_file,
            transfers::begin_upload,
            transfers::write_upload,
            transfers::forget_upload,
            transfers::take_download,
            commands::choose_files_to_import,
            kit_files::choose_kit_files,
            kit_files::write_chosen_file,
            kit_files::reveal_chosen_file,
            kit_files::forget_chosen_files,
            commands::reveal_workspace_folder,
            commands::choose_workspace_folder,
            commands::set_workspace_folder,
            commands::list_vaults,
            commands::add_vault,
            commands::add_sample_workspace,
            commands::remove_vault,
            commands::rename_vault,
            commands::set_active_vault,
            commands::choose_directory,
            commands::open_workspace_window,
            commands::choose_agent_analysis_directory,
            commands::store_secure_value,
            commands::read_secure_value,
            commands::delete_secure_value,
            commands::updates_get_state,
            commands::updates_check,
            commands::updates_download,
            commands::updates_install,
            commands::updates_set_beta_channel,
            commands::updates_set_auto_check,
            commands::instance_set_sharing,
            commands::proxy_get,
            commands::proxy_save,
            commands::proxy_test,
            commands::proxy_restart_backend,
        ])
        .setup(setup)
        .build(context);
    let app = match app {
        Ok(app) => app,
        Err(error) => {
            eprintln!("failed to start Kition: {error}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        RunEvent::ExitRequested { code, api, .. } => on_exit_requested(app, code, &api),
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } if urls.iter().any(|url| url.scheme() == "file") => {
            open_files::receive(app, open_files::file_urls(urls));
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::show_main(app),
        #[cfg(target_os = "macos")]
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } if label == MAIN_WINDOW => window_menu::set_open(app, false),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::{Unfinished, bundled_kit_manifests};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    #[test]
    fn quitting_waits_for_the_work_still_running() {
        let unfinished = Unfinished::new();
        let stored = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&stored);
        unfinished.track(tauri::async_runtime::spawn_blocking(move || {
            std::thread::sleep(Duration::from_millis(100));
            done.store(true, Ordering::SeqCst);
        }));
        tauri::async_runtime::block_on(unfinished.finish());
        assert!(stored.load(Ordering::SeqCst));
    }

    /// A release build stores its assets compressed: the manifests are what `read` answers, never
    /// the stored bytes, or the runtime knows no kit and every kit save fails (`no kit edits`).
    #[test]
    fn kit_manifests_are_read_as_served() {
        let paths = [
            "/kits/sheet-ui/kit.json",
            "/kits/note-ui/kit.json",
            "/kits/sheet-ui/engine/kit.json",
            "/kits/kit.json",
            "/index.html",
        ]
        .map(str::to_owned);
        let manifests = bundled_kit_manifests(paths, |path| {
            Some(format!("{{\"path\":\"{path}\"}}").into_bytes())
        });
        assert_eq!(
            manifests,
            [
                "{\"path\":\"/kits/note-ui/kit.json\"}",
                "{\"path\":\"/kits/sheet-ui/kit.json\"}",
            ]
        );
    }

    #[test]
    fn an_unreadable_manifest_is_skipped() {
        let paths = ["/kits/note-ui/kit.json", "/kits/sheet-ui/kit.json"].map(str::to_owned);
        let manifests = bundled_kit_manifests(paths, |path| {
            path.contains("sheet")
                .then(|| b"{}".to_vec())
                .or(Some(vec![0x8b, 0xff]))
        });
        assert_eq!(manifests, ["{}"]);
    }
}
