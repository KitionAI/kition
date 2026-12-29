//! The windows on the screen: creation, navigation rules, and window actions.

use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, LogicalPosition, Manager, Runtime, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::desktop::{Desktop, MAIN_WINDOW};
use crate::env::env_value;
use crate::external::{is_trusted_navigation, normalize_external_url};
use crate::windows::Windows;
use crate::workspace_window::Screen;

const SIZE: (f64, f64) = (1440.0, 900.0);
/// How far a new window is from the front one, to the right and down.
const STEP: f64 = 28.0;
const LIGHT_BACKGROUND: Color = Color(0xff, 0xff, 0xff, 0xff);
const DARK_BACKGROUND: Color = Color(0x1b, 0x1e, 0x22, 0xff);

/// The saved theme: `light`, `dark`, or `auto`.
fn saved_theme(desktop: &Desktop) -> String {
    desktop
        .shared
        .saved_setting("/general/theme")
        .and_then(|theme| theme.as_str().map(str::to_owned))
        .filter(|theme| matches!(theme.as_str(), "light" | "dark" | "auto"))
        .unwrap_or_else(|| "light".to_owned())
}

/// What the renderer reads before any module runs. The main frame only (Tauri's
/// `initialization_script`), never a kit's frame. The API token is a separate, hidden property
/// the renderer's `runtimeAuth.ts` takes and deletes as it loads, so it is not left on `window`.
fn bootstrap_script(desktop: &Desktop) -> String {
    let env = desktop.env();
    let globals = json!({
        "shell": "tauri",
        "backendOrigin": env.backend_url,
        "platform": env.platform,
        "oneInstall": kition_core::config::one_install(&|name| Some(env_value(name))),
    });
    let token = json!(desktop.supervisor.api_token());
    format!(
        "window.__KITION_DESKTOP__ = Object.freeze({globals});\n\
         Object.defineProperty(window, '__KITION_API_TOKEN__', {{ value: {token}, configurable: true, enumerable: false, writable: false }});"
    )
}

fn open_externally<R: Runtime>(app: &AppHandle<R>, url: &Url) {
    match normalize_external_url(url.as_str()) {
        Ok(url) => {
            let _ = app.opener().open_url(url, None::<&str>);
        }
        Err(error) => eprintln!("blocked navigation to {url}: {error}"),
    }
}

/// Where a new window goes: a step from the front one, when it is all on the same screen there;
/// otherwise the system chooses.
fn beside_front<R: Runtime>(app: &AppHandle<R>) -> Option<LogicalPosition<f64>> {
    let front = app.state::<Windows>().on_screen().into_iter().next()?;
    let window = front.window(app)?;
    let scale = window.scale_factor().ok()?;
    let at = window.outer_position().ok()?.to_logical::<f64>(scale);
    let at = LogicalPosition::new(at.x + STEP, at.y + STEP);
    let monitor = window.current_monitor().ok()??;
    let from = monitor.position().to_logical::<f64>(monitor.scale_factor());
    let size = monitor.size().to_logical::<f64>(monitor.scale_factor());
    let fits = at.x + SIZE.0 <= from.x + size.width && at.y + SIZE.1 <= from.y + size.height;
    fits.then_some(at)
}

/// Creates the window of `desktop`, which is on the screen once its page has loaded.
fn create<R: Runtime>(app: &AppHandle<R>, desktop: &Desktop) -> tauri::Result<()> {
    let label = desktop.label.as_str();
    let theme = saved_theme(desktop);
    let navigation_app = app.clone();
    let new_window_app = app.clone();
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("Kition")
        .inner_size(SIZE.0, SIZE.1)
        .min_inner_size(1200.0, 760.0)
        .visible(false)
        .background_color(if theme == "dark" {
            DARK_BACKGROUND
        } else {
            LIGHT_BACKGROUND
        })
        .initialization_script(bootstrap_script(desktop))
        // Agents work in Kition while the person is in another app: the kit editors in this
        // window answer their tool calls, so the webview must keep running when the window is
        // hidden or covered (WebKit suspends a hidden page's tasks otherwise).
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        // Files dropped from the OS reach the page as HTML5 drops, so the
        // workspace tree and the agent composer can import them.
        .disable_drag_drop_handler()
        .on_new_window(move |url, _features| {
            open_externally(&new_window_app, &url);
            NewWindowResponse::Deny
        })
        .on_page_load(|window, payload| match payload.event() {
            PageLoadEvent::Started => {
                crate::quit::page_left(window.app_handle(), window.label());
            }
            PageLoadEvent::Finished => {
                let _ = window.show();
            }
        });
    // `tauri dev` serves the renderer from the dev server; packaged builds
    // serve it from the app's own scheme.
    let dev_url = app
        .config()
        .build
        .dev_url
        .clone()
        .filter(|_| tauri::is_dev());
    builder = builder.on_navigation(move |url| {
        let trusted = match &dev_url {
            Some(dev_url) => is_trusted_navigation(url, dev_url),
            None => {
                url.scheme() == "tauri"
                    || url.host_str() == Some("tauri.localhost")
                    || url.as_str() == "about:blank"
            }
        };
        if !trusted {
            open_externally(&navigation_app, url);
        }
        trusted
    });
    if let Some(at) = beside_front(app) {
        builder = builder.position(at.x, at.y);
    }
    if let Some(proxy) = desktop
        .shared
        .proxy()
        .active_url()
        .and_then(|url| Url::parse(&url).ok())
        .filter(|url| matches!(url.scheme(), "http" | "socks5"))
    {
        builder = builder.proxy_url(proxy);
    }
    #[cfg(target_os = "macos")]
    {
        // Inset the traffic lights to line up with the sidebar header controls.
        builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(14.0, 20.0));
    }
    #[cfg(target_os = "linux")]
    {
        builder = builder
            .on_permission_request(|_, kind| crate::web_permissions::linux_main_window(kind));
    }
    if label != MAIN_WINDOW {
        builder = own_storage(builder, desktop);
    }
    let window = builder.build()?;
    if theme == "auto" && window.theme().is_ok_and(|current| current == Theme::Dark) {
        let _ = window.set_background_color(Some(DARK_BACKGROUND));
    }
    app.state::<Windows>().in_front(label);
    front_changed(app);
    name_all(app);
    Ok(())
}

/// Gives each window but the first its own browser storage, so two windows do
/// not overwrite each other's open tabs.
fn own_storage<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
    desktop: &Desktop,
) -> WebviewWindowBuilder<'a, R, M> {
    let profile = desktop.env().data_dir;
    #[cfg(target_os = "macos")]
    {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(profile.to_string_lossy().as_bytes());
        let mut identifier = [0u8; 16];
        identifier.copy_from_slice(&digest[..16]);
        builder.data_store_identifier(identifier)
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder.data_directory(profile.join("webview"))
    }
}

/// Brings the window of `desktop` to the front, on the screen first when it is not there.
pub fn show<R: Runtime>(app: &AppHandle<R>, desktop: &Desktop) -> Result<(), String> {
    if let Some(window) = desktop.window(app) {
        if window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    // Another call creates it at this moment: it comes to the front by itself.
    if desktop.appears.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let created = create(app, desktop);
    desktop.appears.store(false, Ordering::Release);
    created.map_err(|error| error.to_string())
}

/// Shows the window last in front; the first one when none is on the screen.
pub fn show_front<R: Runtime>(app: &AppHandle<R>) {
    let Some(desktop) = app.state::<Windows>().front() else {
        return;
    };
    if let Err(error) = show(app, &desktop) {
        eprintln!("failed to show the window: {error}");
    }
}

/// Another window is in front, or what the menu says of it changed.
pub fn front_changed<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || crate::menu::follow_front(&handle));
}

/// Gives every window on the screen its title.
pub fn name_all<R: Runtime>(app: &AppHandle<R>) {
    for (label, title) in crate::open_windows::titles(&app.state::<Windows>()) {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.set_title(&title);
        }
    }
}

impl<R: Runtime> Screen for AppHandle<R> {
    fn show(&self, desktop: &Desktop) -> Result<(), String> {
        show(self, desktop)
    }

    fn tell(&self, label: &str, event: &str, payload: Value) {
        let _ = self.emit_to(label, event, payload);
    }

    fn is_shown(&self, label: &str) -> bool {
        self.get_webview_window(label)
            .is_none_or(|window| window.is_visible().unwrap_or(true))
    }

    fn reload(&self, label: &str) {
        if let Some(window) = self.get_webview_window(label) {
            let _ = window.reload();
        }
    }

    fn name_windows(&self) {
        name_all(self);
    }
}

pub fn toggle_devtools<R: Runtime>(window: &WebviewWindow<R>) {
    if window.is_devtools_open() {
        window.close_devtools();
    } else {
        window.open_devtools();
    }
}

pub fn window_action<R: Runtime>(
    app: &AppHandle<R>,
    desktop: &Desktop,
    action: &str,
) -> Result<(), String> {
    let window = desktop.window(app).ok_or("the window is closed")?;
    let result = match action {
        "minimise" => window.minimize(),
        "toggle-maximise" => {
            if window.is_maximized().unwrap_or(false) {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        "fullscreen" => window.set_fullscreen(!window.is_fullscreen().unwrap_or(false)),
        "reload" => window.reload(),
        "toggle-devtools" => {
            toggle_devtools(&window);
            Ok(())
        }
        "center" => window.center(),
        "front" => {
            let (app, label) = (app.clone(), desktop.label.clone());
            window.run_on_main_thread(move || crate::app_focus::bring_to_front(&app, &label))
        }
        "quit" => {
            app.exit(0);
            Ok(())
        }
        other => return Err(format!("unsupported window action: {other}")),
    };
    result.map_err(|error| error.to_string())
}
