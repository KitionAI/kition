//! The native application menu.

use tauri::menu::{AboutMetadataBuilder, Menu, MenuEvent, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

pub const MENU_EVENT: &str = "desktop:menu";
const NAVIGATE_SETTINGS: &str = "navigate-settings";
const WINDOW_ACTION_PREFIX: &str = "window:";
/// Quit and Reload drop the edits that live only in the page (a kit document's unsaved edits),
/// so they go to the renderer, which asks first and then quits or reloads through
/// `window_action` (`src/services/desktopLeave.ts`).
pub const QUIT: &str = "quit";
const RELOAD_WINDOW: &str = "reload-window";
/// Kition's community, each opened in the system's browser: the menu row's id, its label, and its
/// address (the website's `SITE_LINKS` and the sidebar's Community menu,
/// `src/features/community/communityLinks.ts`).
pub const COMMUNITY: [(&str, &str, &str); 3] = [
    (
        "community:discord",
        "Join the Discord",
        "https://discord.gg/bFSjRDjVY",
    ),
    (
        "community:reddit",
        "Kition on Reddit",
        "https://www.reddit.com/r/Kition",
    ),
    (
        "community:github",
        "Star Kition on GitHub",
        "https://github.com/KitionAI/kition",
    ),
];

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Option<Menu<R>>> {
    let macos = cfg!(target_os = "macos");
    let menu = Menu::new(app)?;
    if macos {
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
    }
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
    if cfg!(windows) {
        return Ok(Some(menu));
    }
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
    menu.append(
        &SubmenuBuilder::new(app, "Go")
            .item(&MenuItemBuilder::with_id(NAVIGATE_SETTINGS, "Settings").build(app)?)
            .build()?,
    )?;
    let devtools = MenuItemBuilder::with_id("window:toggle-devtools", "Toggle Developer Tools")
        .accelerator(if macos { "Alt+CmdOrCtrl+I" } else { "F12" })
        .build(app)?;
    let mut minimize = MenuItemBuilder::with_id("window:minimise", "Minimize");
    if macos {
        minimize = minimize.accelerator("CmdOrCtrl+M");
    }
    menu.append(
        &SubmenuBuilder::new(app, "Window")
            .item(&MenuItemBuilder::with_id("window:center", "Center Window").build(app)?)
            .item(&MenuItemBuilder::with_id("window:fullscreen", "Toggle Full Screen").build(app)?)
            .item(&MenuItemBuilder::with_id(RELOAD_WINDOW, "Reload Current Page").build(app)?)
            .item(&devtools)
            .item(&minimize.build(app)?)
            .build()?,
    )?;
    let mut help = SubmenuBuilder::with_id(app, "help", "Help");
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
    External(&'static str),
}

pub fn action(event: &MenuEvent) -> Option<MenuAction> {
    action_for(event.id().as_ref())
}

fn action_for(id: &str) -> Option<MenuAction> {
    if let Some((_, _, url)) = COMMUNITY.iter().find(|(row, _, _)| *row == id) {
        return Some(MenuAction::External(url));
    }
    if id == "file.saveAs" {
        return Some(MenuAction::Renderer("file.saveAs"));
    }
    if id == NAVIGATE_SETTINGS {
        return Some(MenuAction::Renderer(NAVIGATE_SETTINGS));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_rows_open_the_community_in_the_browser() {
        assert_eq!(
            COMMUNITY.map(|(_, label, url)| (label, url)),
            [
                ("Join the Discord", "https://discord.gg/bFSjRDjVY"),
                ("Kition on Reddit", "https://www.reddit.com/r/Kition"),
                (
                    "Star Kition on GitHub",
                    "https://github.com/KitionAI/kition"
                ),
            ]
        );
        for (id, _, url) in COMMUNITY {
            assert_eq!(action_for(id), Some(MenuAction::External(url)));
            assert!(crate::external::normalize_external_url(url).is_ok());
        }
        assert_eq!(
            action_for("window:center"),
            Some(MenuAction::Window("center".into()))
        );
        assert_eq!(action_for("community:other"), None);
    }
}
