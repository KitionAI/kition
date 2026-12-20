//! The native application menu.

use std::sync::Mutex;

use tauri::menu::{AboutMetadataBuilder, Menu, MenuEvent, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

pub const MENU_EVENT: &str = "desktop:menu";
/// Settings in the app menu: its id (the renderer's action, `src/app/Shell.tsx`), its label and
/// its shortcut. Windows and Linux have no app menu; the sidebar's Settings button names the same
/// shortcut there.
const SETTINGS: (&str, &str, &str) = ("settings.open", "Settings…", "CmdOrCtrl+,");
const WINDOW_ACTION_PREFIX: &str = "window:";
/// Quit and Reload drop the edits that live only in the page (a kit document's unsaved edits),
/// so they go to the renderer, which asks first and then quits or reloads through
/// `window_action` (`src/services/desktopLeave.ts`).
pub const QUIT: &str = "quit";
const RELOAD_WINDOW: &str = "reload-window";
/// Kition's community in the Help menu: each row's id, its label, and the key of its address in
/// `src/features/community/community-links.json`, the one place the addresses live (the window's
/// marks read it too).
const COMMUNITY: [(&str, &str, &str); 4] = [
    ("community:discord", "Join the Discord", "discord"),
    ("community:reddit", "Kition on Reddit", "reddit"),
    ("community:github", "Star Kition on GitHub", "github"),
    ("community:sponsor", "Sponsor Kition", "sponsor"),
];
/// Getting Started in the Help menu: the checklist (its label shows the progress, which the
/// renderer sets with `set_help_menu`), and Reopen Onboarding, which goes back to the launcher's
/// sample entry and shows the checklist again (`src/app/Shell.tsx`).
const GETTING_STARTED: (&str, &str) = ("help.gettingStarted", "Getting Started");
const REOPEN_ONBOARDING: (&str, &str) = ("help.reopenOnboarding", "Reopen Onboarding…");
const COMMUNITY_ADDRESSES: &str = include_str!("../../src/features/community/community-links.json");
/// The renderer action sent after "Star Kition on GitHub" opened the page: the renderer's star
/// prompt (`src/features/starPrompt/`) takes it as an answer and never asks again.
const STARRED_ON_GITHUB: (&str, &str) = ("community:github", "community.github");

/// The address `community-links.json` gives for `key`.
fn community_address(key: &str) -> Option<String> {
    let addresses: serde_json::Value = serde_json::from_str(COMMUNITY_ADDRESSES).ok()?;
    addresses.get(key)?.as_str().map(str::to_owned)
}

/// The menu bar of macOS. Linux and Windows have none: the window's own top bar and each
/// editor's menus (File, Edit, ...) inside the window are the menus there, and a second row of
/// native menus above them would repeat them. F12 opens the developer tools there
/// (`src/services/desktopClient/tauriBridge.ts`).
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Option<Menu<R>>> {
    if !cfg!(target_os = "macos") {
        return Ok(None);
    }
    let menu = Menu::new(app)?;
    let about = AboutMetadataBuilder::new()
        .name(Some("Kition Desktop"))
        .version(Some(app.package_info().version.to_string()))
        .copyright(Some(
            "Copyright \u{a9} 2026 the Kition authors. Licensed under the Apache License 2.0.",
        ))
        .comments(Some(
            "Documents, data tables, and AI agents in one workspace.",
        ))
        .build();
    menu.append(
        &SubmenuBuilder::new(app, "Kition")
            .about(Some(about))
            .separator()
            .item(
                &MenuItemBuilder::with_id(SETTINGS.0, SETTINGS.1)
                    .accelerator(SETTINGS.2)
                    .build(app)?,
            )
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .item(
                &MenuItemBuilder::with_id(QUIT, "Quit Kition Desktop")
                    .accelerator("CmdOrCtrl+Q")
                    .build(app)?,
            )
            .build()?,
    )?;
    menu.append(
        &SubmenuBuilder::with_id(app, "file", "File")
            .item(
                &MenuItemBuilder::with_id("file.saveAs", "Save As…")
                    .enabled(false)
                    .accelerator("CmdOrCtrl+Shift+S")
                    .build(app)?,
            )
            .build()?,
    )?;
    menu.append(
        &SubmenuBuilder::new(app, "Edit")
            .undo()
            .redo()
            .separator()
            .cut()
            .copy()
            .paste()
            .separator()
            .select_all()
            .build()?,
    )?;
    let devtools = MenuItemBuilder::with_id("window:toggle-devtools", "Toggle Developer Tools")
        .accelerator("Alt+CmdOrCtrl+I")
        .build(app)?;
    let minimize =
        MenuItemBuilder::with_id("window:minimise", "Minimize").accelerator("CmdOrCtrl+M");
    menu.append(
        &SubmenuBuilder::new(app, "Window")
            .item(&MenuItemBuilder::with_id("window:center", "Center Window").build(app)?)
            .item(&MenuItemBuilder::with_id("window:fullscreen", "Toggle Full Screen").build(app)?)
            .item(&MenuItemBuilder::with_id(RELOAD_WINDOW, "Reload Current Page").build(app)?)
            .item(&devtools)
            .item(&minimize.build(app)?)
            .build()?,
    )?;
    let mut help = SubmenuBuilder::with_id(app, "help", "Help")
        .item(&MenuItemBuilder::with_id(GETTING_STARTED.0, GETTING_STARTED.1).build(app)?)
        .item(&MenuItemBuilder::with_id(REOPEN_ONBOARDING.0, REOPEN_ONBOARDING.1).build(app)?)
        .separator();
    for (id, label, _) in COMMUNITY {
        help = help.item(&MenuItemBuilder::with_id(id, label).build(app)?);
    }
    menu.append(&help.build()?)?;
    Ok(Some(menu))
}

/// The menu actions the app handles: a renderer navigation, a window
/// action such as `center`, or an address for the system's browser.
#[derive(Debug, PartialEq, Eq)]
pub enum MenuAction {
    Renderer(&'static str),
    Window(String),
    External(String),
}

pub fn action(event: &MenuEvent) -> Option<MenuAction> {
    action_for(event.id().as_ref())
}

fn action_for(id: &str) -> Option<MenuAction> {
    if let Some((_, _, key)) = COMMUNITY.iter().find(|(row, _, _)| *row == id) {
        return community_address(key).map(MenuAction::External);
    }
    if id == "file.saveAs" {
        return Some(MenuAction::Renderer("file.saveAs"));
    }
    if id == SETTINGS.0 {
        return Some(MenuAction::Renderer(SETTINGS.0));
    }
    if id == GETTING_STARTED.0 {
        return Some(MenuAction::Renderer(GETTING_STARTED.0));
    }
    if id == REOPEN_ONBOARDING.0 {
        return Some(MenuAction::Renderer(REOPEN_ONBOARDING.0));
    }
    if id == QUIT {
        return Some(MenuAction::Renderer(QUIT));
    }
    if id == RELOAD_WINDOW {
        return Some(MenuAction::Renderer(RELOAD_WINDOW));
    }
    id.strip_prefix(WINDOW_ACTION_PREFIX)
        .map(|action| MenuAction::Window(action.to_owned()))
}

/// A Help row chosen while no window was open (macOS keeps running without one): the window
/// opened for it takes it once its page runs (`take_menu_action`), as an event sent before then
/// reaches no page.
static WAITING_ACTION: Mutex<Option<&'static str>> = Mutex::new(None);

/// Whether `action` opens the window when none is open, and reaches its page once it runs.
pub fn opens_window(action: &str) -> bool {
    action == GETTING_STARTED.0 || action == REOPEN_ONBOARDING.0
}

/// Keeps `action` for the window about to open; a later one replaces it.
pub fn wait_for_window(action: &'static str) {
    if let Ok(mut waiting) = WAITING_ACTION.lock() {
        *waiting = Some(action);
    }
}

/// The Help row chosen before this window's page ran, once (`wait_for_window`).
#[tauri::command]
pub fn take_menu_action() -> Option<String> {
    WAITING_ACTION
        .lock()
        .ok()
        .and_then(|mut waiting| waiting.take())
        .map(str::to_owned)
}

/// The renderer action that follows a Help row once its page opened in the browser, if any.
pub fn renderer_follow_up(event: &MenuEvent) -> Option<&'static str> {
    follow_up_for(event.id().as_ref())
}

fn follow_up_for(id: &str) -> Option<&'static str> {
    (id == STARRED_ON_GITHUB.0).then_some(STARRED_ON_GITHUB.1)
}

pub fn emit_renderer_action<R: Runtime>(app: &AppHandle<R>, action: &str) {
    let _ = app.emit(MENU_EVENT, serde_json::json!({ "action": action }));
}

#[tauri::command]
pub fn set_save_as_enabled(
    app: AppHandle,
    enabled: bool,
    file_label: String,
    save_as_label: String,
) -> Result<(), String> {
    if let Some(file) = app.menu().and_then(|menu| menu.get("file"))
        && let Some(submenu) = file.as_submenu()
        && let Some(item) = submenu.get("file.saveAs")
        && let Some(row) = item.as_menuitem()
    {
        submenu
            .set_text(file_label)
            .map_err(|error| error.to_string())?;
        row.set_text(save_as_label)
            .map_err(|error| error.to_string())?;
        row.set_enabled(enabled)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The Help menu's Getting Started rows in the renderer's language, Getting Started with the
/// checklist's progress ("Getting Started (2 of 6)").
#[tauri::command]
pub fn set_help_menu(
    app: AppHandle,
    getting_started_label: String,
    reopen_onboarding_label: String,
) -> Result<(), String> {
    let Some(help) = app.menu().and_then(|menu| menu.get("help")) else {
        return Ok(());
    };
    let Some(submenu) = help.as_submenu() else {
        return Ok(());
    };
    for (id, label) in [
        (GETTING_STARTED.0, getting_started_label),
        (REOPEN_ONBOARDING.0, reopen_onboarding_label),
    ] {
        if let Some(item) = submenu.get(id)
            && let Some(row) = item.as_menuitem()
        {
            row.set_text(label).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_rows_open_the_community_in_the_browser() {
        let rows: Vec<_> = COMMUNITY
            .iter()
            .map(|(id, label, _)| (*label, action_for(id)))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "Join the Discord",
                    Some(MenuAction::External(
                        community_address("discord").unwrap_or_default()
                    ))
                ),
                (
                    "Kition on Reddit",
                    Some(MenuAction::External(
                        "https://www.reddit.com/r/Kition".into()
                    ))
                ),
                (
                    "Star Kition on GitHub",
                    Some(MenuAction::External(
                        "https://github.com/KitionAI/kition".into()
                    ))
                ),
                (
                    "Sponsor Kition",
                    Some(MenuAction::External("https://sponsor.kition.ai".into()))
                ),
            ]
        );
        for (_, _, key) in COMMUNITY {
            let url = community_address(key).unwrap_or_default();
            assert!(url.starts_with("https://"), "{key}: {url}");
            assert!(crate::external::normalize_external_url(&url).is_ok());
        }
        assert_eq!(
            action_for("window:center"),
            Some(MenuAction::Window("center".into()))
        );
        assert_eq!(action_for("community:other"), None);
    }

    #[test]
    fn star_on_github_also_answers_the_star_prompt() {
        assert!(
            COMMUNITY
                .iter()
                .any(|(id, _, key)| *id == STARRED_ON_GITHUB.0 && *key == "github")
        );
        assert_eq!(follow_up_for("community:github"), Some("community.github"));
        for id in [
            "community:discord",
            "community:reddit",
            "community:sponsor",
            "settings.open",
        ] {
            assert_eq!(follow_up_for(id), None, "{id}");
        }
    }

    #[test]
    fn settings_is_in_the_app_menu_with_its_shortcut() {
        assert_eq!(SETTINGS, ("settings.open", "Settings…", "CmdOrCtrl+,"));
        assert_eq!(
            action_for(SETTINGS.0),
            Some(MenuAction::Renderer("settings.open"))
        );
        assert_eq!(action_for("navigate-settings"), None);
    }

    #[test]
    fn getting_started_rows_chosen_with_no_window_wait_for_the_page_once() {
        assert!(opens_window("help.gettingStarted"));
        assert!(opens_window("help.reopenOnboarding"));
        assert!(!opens_window("quit"));
        wait_for_window(GETTING_STARTED.0);
        wait_for_window(REOPEN_ONBOARDING.0);
        assert_eq!(take_menu_action().as_deref(), Some("help.reopenOnboarding"));
        assert_eq!(take_menu_action(), None);
    }

    #[test]
    fn getting_started_rows_go_to_the_renderer() {
        assert_eq!(
            action_for("help.gettingStarted"),
            Some(MenuAction::Renderer("help.gettingStarted"))
        );
        assert_eq!(
            action_for("help.reopenOnboarding"),
            Some(MenuAction::Renderer("help.reopenOnboarding"))
        );
    }
}
