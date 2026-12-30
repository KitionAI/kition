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
// The tests run on every system; the Dock is macOS's, and the menu names its row.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
mod dock_menu;
#[cfg(target_os = "macos")]
mod edit_menu;
mod env;
mod external;
mod feedback;
mod images;
mod install_folder;
mod kit_files;
mod mail;
mod menu;
mod open_files;
mod open_windows;
mod originals;
mod pdf;
mod policy;
#[cfg(any(windows, test))]
mod powershell;
mod printing;
mod proxy;
mod quit;
mod reopen;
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
mod windows;
mod workspace;
mod workspace_window;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tauri_plugin_opener::OpenerExt;

use crate::desktop::{Desktop, MAIN_WINDOW, Shared};
use crate::env::{DesktopEnv, env_value};
use crate::updates::UpdateManager;
use crate::windows::Windows;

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

/// "Star Kition on GitHub" opened the page: the shell stores the star
/// prompt's answer itself (no window may be open to do it), then tells every
/// window, which reads it again.
fn answer_star_prompt(app: &AppHandle, action: &'static str) {
    let app = app.clone();
    let data_dir = app.state::<Windows>().shared.data_dir.clone();
    STAR_ANSWERS.track(tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = desktop_state::complete_star_prompt(&data_dir) {
            eprintln!("{error}");
        }
        menu::emit_to_every_page(&app, action);
    }));
}

fn on_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
    let front = app.state::<Windows>().front();
    let front = front.filter(|desktop| desktop.window(app).is_some());
    match menu::action(&event) {
        Some(menu::MenuAction::Renderer(menu::QUIT)) => quit::ask(app),
        // A Help row with no window open: the window opens, and its page takes the row once it runs.
        Some(menu::MenuAction::Renderer(action))
            if menu::opens_window(action) && front.is_none() =>
        {
            menu::wait_for_window(action);
            window::show_front(app);
        }
        #[cfg(target_os = "macos")]
        Some(menu::MenuAction::Renderer(action)) if edit_menu::run(app, action) => {}
        Some(menu::MenuAction::Renderer(action)) => menu::emit_renderer_action(app, action),
        Some(menu::MenuAction::Window(action)) => {
            if let Some(front) = front
                && let Err(error) = window::window_action(app, &front, &action)
            {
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
    // A browser sign-in brings its window to the front (the window's runtime serves the callback).
    kition_desktop::register_app_focus(std::sync::Arc::new(app_focus::WindowFocus(handle.clone())));
    #[cfg(target_os = "macos")]
    app_focus::claim_url_scheme(&app.config().identifier);
    if let Some(menu) = menu::build(&handle)? {
        app.set_menu(menu)?;
    }
    app.on_menu_event(on_menu_event);
    #[cfg(target_os = "macos")]
    {
        menu::lists_windows(&handle)?;
        quit::take_questions(&handle);
        dock_menu::start(&handle);
    }

    let windows = app.state::<Windows>();
    let shared = Arc::clone(&windows.shared);
    // `tauri dev` serves the renderer from the dev server, an origin the runtimes must allow.
    let dev_url = app.config().build.dev_url.as_ref();
    if let Some(url) = dev_url.filter(|_| tauri::is_dev()) {
        let _ = shared.dev_origin.set(url.origin().ascii_serialization());
    }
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
    command::start(app.package_info(), &manifests);
    let _ = shared.kit_manifests.set(manifests);
    let list = reopen::prepare(&windows);
    let updates = app.state::<UpdateManager>();
    updates.set_proxy(shared.proxy().active_url());

    use tauri_plugin_deep_link::DeepLinkExt;
    #[cfg(any(windows, target_os = "linux"))]
    if let Err(error) = app.deep_link().register_all() {
        eprintln!("failed to register the kition:// link handler: {error}");
    }
    let links = handle.clone();
    app.deep_link().on_open_url(move |event| {
        if event.urls().iter().any(|url| url.scheme() == "kition") {
            window::show_front(&links);
        }
    });

    tauri::async_runtime::spawn(async move {
        reopen::open(&handle.state::<Windows>(), &handle, list).await;
        open_files::windows_ready(&handle);
        UpdateManager::start(handle.clone());
    });
    Ok(())
}

/// The window `label` is closed. On macOS the first one's workspace goes on without it, so that Kition
/// has it at once when its window opens again.
fn on_window_closed(app: &AppHandle, label: &str) {
    let windows = app.state::<Windows>();
    if cfg!(target_os = "macos") && label == MAIN_WINDOW {
        windows.off_screen(label);
        if let Some(main) = windows.of(label) {
            main.page_ended();
        }
        window::name_all(app);
    } else if let Some(desktop) = windows.remove(label) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            workspace_window::close(&app.state::<Windows>(), &app, &desktop).await;
        });
    }
    quit::window_closed(app, label);
    window::front_changed(app);
}

fn on_exit_requested(app: &AppHandle, code: Option<i32>, api: &tauri::ExitRequestApi) {
    // Closing the last window keeps the app running on macOS.
    if code.is_none() && cfg!(target_os = "macos") {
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
        let windows = app.state::<Windows>();
        while !windows.saves_end().await {
            // With every window closed nobody waits for Kition: it ends once the file is saved.
            if windows.front().is_some() {
                stay_for_a_save(&app);
                return;
            }
        }
        let ended = windows.all_end().await;
        // A star prompt answer the Help menu is still storing (it may wait for another
        // process's lock) is stored before the app quits.
        STAR_ANSWERS.finish().await;
        CLEANED_UP.store(true, Ordering::SeqCst);
        // No page writes any more, however long the rest takes.
        std::mem::forget(ended);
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
    let front = app.state::<Windows>().front();
    if front.is_some_and(|desktop| desktop.window(app).is_some()) {
        menu::emit_renderer_action(app, menu::STILL_SAVING);
    } else {
        menu::wait_for_window(menu::STILL_SAVING);
    }
    let app = app.clone();
    let _ = app
        .clone()
        .run_on_main_thread(move || window::show_front(&app));
}

/// Points every HTTP client in the process at the user's proxy. This runs
/// before any other thread starts, so changing the environment is safe.
fn apply_proxy_environment(shared: &Shared) {
    let overrides = shared.proxy().env_overrides();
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

/// A version whose workspace windows were programs of their own starts itself like that after it was
/// updated from one of them: Kition starts anew as it does otherwise. Answers whether it did.
fn starts_as_one(args: &[String]) -> bool {
    const WINDOW: &str = "--kition-workspace-window";
    if !args.iter().any(|arg| arg == WINDOW) {
        return false;
    }
    let started = std::env::current_exe().and_then(|kition| {
        std::process::Command::new(kition)
            .env_remove("KITION_DESKTOP_API_PORT")
            .env_remove("KITION_DESKTOP_SHARED_DATA_DIR")
            .env_remove("KITION_DESKTOP_SESSION")
            .spawn()
    });
    if let Err(error) = &started {
        eprintln!("Kition does not start: {error}");
    }
    started.is_ok()
}

pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    if starts_as_one(&args) {
        return;
    }
    if command::flagged(&args, context) {
        return;
    }
    let context = context();
    // The app session begins with the process.
    desktop_state::session();
    let env = match DesktopEnv::resolve(&args) {
        Ok(env) => env,
        Err(error) => {
            eprintln!("failed to prepare the Kition data directory: {error}");
            std::process::exit(1);
        }
    };
    let app_version = context.package_info().version.to_string();
    let shared = Arc::new(Shared::new(&env.data_dir, &app_version));
    apply_proxy_environment(&shared);
    apply_locale_environment();
    init_logging(&env.log_file);
    let main = Arc::new(Desktop::new(MAIN_WINDOW, env, Arc::clone(&shared)));

    let pending = open_files::OpenFiles::default();
    pending.enqueue(open_files::arguments(&args));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            open_files::receive(app, open_files::arguments(&argv));
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Windows::new(shared, main))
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
            commands::read_renewed_document,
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
            open_files::reveal_external_file,
            open_files::keep_written_file,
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
            commands::show_open_workspace,
            commands::set_window_document,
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
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => window::show_front(app),
        RunEvent::WindowEvent { label, event, .. } => match event {
            WindowEvent::Focused(true) => {
                app.state::<Windows>().in_front(&label);
                window::front_changed(app);
            }
            WindowEvent::Destroyed => on_window_closed(app, &label),
            _ => {}
        },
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
