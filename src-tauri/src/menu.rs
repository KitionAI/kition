//! The native application menu.

use std::collections::HashMap;
use std::sync::Mutex;

use tauri::menu::{
    AboutMetadata, AboutMetadataBuilder, Menu, MenuEvent, MenuId, MenuItemBuilder, MenuItemKind,
    PredefinedMenuItem, SubmenuBuilder,
};
use tauri::{AppHandle, Emitter, Manager, Runtime};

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
/// renderer sets with `set_menu_labels`), and Reopen Onboarding, which goes back to the launcher's
/// sample entry and shows the checklist again (`src/app/Shell.tsx`).
const GETTING_STARTED: (&str, &str) = ("help.gettingStarted", "Getting Started");
const REOPEN_ONBOARDING: (&str, &str) = ("help.reopenOnboarding", "Reopen Onboarding…");
const COMMUNITY_ADDRESSES: &str = include_str!("../../src/features/community/community-links.json");
/// The renderer action sent after "Star Kition on GitHub" opened the page: the renderer's star
/// prompt (`src/features/starPrompt/`) takes it as an answer and never asks again.
const STARRED_ON_GITHUB: (&str, &str) = ("community:github", "community.github");

/// The menu's other rows a person reads: each row's id and its English label. The menu is built
/// with these labels; the renderer then names every row in the interface language, and again when
/// the language changes, through `set_menu_labels` (`src/services/desktopClient/nativeMenu.ts`
/// lists the same ids). The rows macOS makes (About, Services, Hide, Undo, ...) have an id of
/// their own, which `MenuRows` keeps.
const ROWS: [(&str, &str); 25] = [
    (ABOUT, "About Kition Desktop"),
    (
        ABOUT_COMMENTS,
        "Documents, data tables, and AI agents in one workspace.",
    ),
    ("app.services", "Services"),
    ("app.hide", "Hide Kition Desktop"),
    ("app.hideOthers", "Hide Others"),
    ("app.showAll", "Show All"),
    (QUIT, "Quit Kition Desktop"),
    ("file", "File"),
    ("file.saveAs", "Save As…"),
    ("edit", "Edit"),
    ("edit.undo", "Undo"),
    ("edit.redo", "Redo"),
    ("edit.cut", "Cut"),
    ("edit.copy", "Copy"),
    ("edit.paste", "Paste"),
    ("edit.selectAll", "Select All"),
    ("window", "Window"),
    ("window:center", "Center Window"),
    ("window:fullscreen", "Toggle Full Screen"),
    (RELOAD_WINDOW, "Reload Current Page"),
    ("window:toggle-devtools", "Toggle Developer Tools"),
    ("window:minimise", "Minimize"),
    ("help", "Help"),
    (GETTING_STARTED.0, GETTING_STARTED.1),
    (REOPEN_ONBOARDING.0, REOPEN_ONBOARDING.1),
];
/// The About row, and the line under the name in the About panel (the panel is made with the
/// row, so a new line means a new row).
const ABOUT: &str = "app.about";
const ABOUT_COMMENTS: &str = "app.aboutComments";
/// The app menu, whose first row is About.
const APP_MENU: &str = "app";

/// Every row the renderer names, with its English label: `ROWS`, Settings and the community rows.
fn menu_rows() -> impl Iterator<Item = (&'static str, &'static str)> {
    ROWS.into_iter()
        .chain([(SETTINGS.0, SETTINGS.1)])
        .chain(COMMUNITY.iter().map(|(id, label, _)| (*id, *label)))
}

/// The English label of row `id`.
fn row_label(id: &str) -> &'static str {
    menu_rows()
        .find(|(row, _)| *row == id)
        .map_or("", |(_, label)| label)
}

/// The ids macOS gave the rows it makes, by row id, and the About panel's line in use. The
/// other rows' menu ids are their row ids.
struct MenuRows {
    ids: Mutex<HashMap<&'static str, MenuId>>,
    /// What the About row shows: its label and the About panel's line.
    about: Mutex<AboutRow>,
}

/// The About row's label and the About panel's line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AboutRow {
    label: String,
    comments: String,
}

impl AboutRow {
    /// The row after `label` and `comments` (each kept when not given), or `None` when the row
    /// already shows them: the row is made again only when its label or its line changes.
    fn after(&self, label: Option<&str>, comments: Option<&str>) -> Option<AboutRow> {
        let next = AboutRow {
            label: label.unwrap_or(&self.label).to_owned(),
            comments: comments.unwrap_or(&self.comments).to_owned(),
        };
        (next != *self).then_some(next)
    }
}

impl MenuRows {
    fn menu_id(&self, row: &str) -> MenuId {
        self.ids
            .lock()
            .ok()
            .and_then(|ids| ids.get(row).cloned())
            .unwrap_or_else(|| MenuId::new(row))
    }
}

/// A row macOS makes, labelled `row`'s English label, its id kept in `rows`.
fn system_row<R: Runtime>(
    rows: &mut HashMap<&'static str, MenuId>,
    row: &'static str,
    item: tauri::Result<PredefinedMenuItem<R>>,
) -> tauri::Result<PredefinedMenuItem<R>> {
    let item = item?;
    rows.insert(row, item.id().clone());
    Ok(item)
}

fn about_metadata<R: Runtime>(app: &AppHandle<R>, comments: &str) -> AboutMetadata<'static> {
    AboutMetadataBuilder::new()
        .name(Some("Kition Desktop"))
        .version(Some(app.package_info().version.to_string()))
        .copyright(Some(
            "Copyright \u{a9} 2026 the Kition authors. Licensed under the Apache License 2.0.",
        ))
        .comments(Some(comments.to_owned()))
        .build()
}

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
    let mut rows = HashMap::new();
    let text = |row: &str| Some(row_label(row));
    let menu = Menu::new(app)?;
    let about = system_row(
        &mut rows,
        ABOUT,
        PredefinedMenuItem::about(
            app,
            text(ABOUT),
            Some(about_metadata(app, row_label(ABOUT_COMMENTS))),
        ),
    )?;
    let services = system_row(
        &mut rows,
        "app.services",
        PredefinedMenuItem::services(app, text("app.services")),
    )?;
    let hide = system_row(
        &mut rows,
        "app.hide",
        PredefinedMenuItem::hide(app, text("app.hide")),
    )?;
    let hide_others = system_row(
        &mut rows,
        "app.hideOthers",
        PredefinedMenuItem::hide_others(app, text("app.hideOthers")),
    )?;
    let show_all = system_row(
        &mut rows,
        "app.showAll",
        PredefinedMenuItem::show_all(app, text("app.showAll")),
    )?;
    menu.append(
        &SubmenuBuilder::with_id(app, APP_MENU, "Kition")
            .item(&about)
            .separator()
            .item(
                &MenuItemBuilder::with_id(SETTINGS.0, SETTINGS.1)
                    .accelerator(SETTINGS.2)
                    .build(app)?,
            )
            .separator()
            .item(&services)
            .separator()
            .item(&hide)
            .item(&hide_others)
            .item(&show_all)
            .separator()
            .item(
                &MenuItemBuilder::with_id(QUIT, row_label(QUIT))
                    .accelerator("CmdOrCtrl+Q")
                    .build(app)?,
            )
            .build()?,
    )?;
    menu.append(
        &SubmenuBuilder::with_id(app, "file", row_label("file"))
            .item(
                &MenuItemBuilder::with_id("file.saveAs", row_label("file.saveAs"))
                    .enabled(false)
                    .accelerator("CmdOrCtrl+Shift+S")
                    .build(app)?,
            )
            .build()?,
    )?;
    let undo = PredefinedMenuItem::undo(app, text("edit.undo"));
    let redo = PredefinedMenuItem::redo(app, text("edit.redo"));
    let cut = PredefinedMenuItem::cut(app, text("edit.cut"));
    let copy = PredefinedMenuItem::copy(app, text("edit.copy"));
    let paste = PredefinedMenuItem::paste(app, text("edit.paste"));
    let select_all = PredefinedMenuItem::select_all(app, text("edit.selectAll"));
    let edit = SubmenuBuilder::with_id(app, "edit", row_label("edit"))
        .item(&system_row(&mut rows, "edit.undo", undo)?)
        .item(&system_row(&mut rows, "edit.redo", redo)?)
        .separator()
        .item(&system_row(&mut rows, "edit.cut", cut)?)
        .item(&system_row(&mut rows, "edit.copy", copy)?)
        .item(&system_row(&mut rows, "edit.paste", paste)?)
        .separator()
        .item(&system_row(&mut rows, "edit.selectAll", select_all)?);
    menu.append(&edit.build()?)?;
    let devtools = MenuItemBuilder::with_id(
        "window:toggle-devtools",
        row_label("window:toggle-devtools"),
    )
    .accelerator("Alt+CmdOrCtrl+I")
    .build(app)?;
    let minimize = MenuItemBuilder::with_id("window:minimise", row_label("window:minimise"))
        .accelerator("CmdOrCtrl+M");
    let mut window = SubmenuBuilder::with_id(app, "window", row_label("window"));
    for row in ["window:center", "window:fullscreen", RELOAD_WINDOW] {
        window = window.item(&MenuItemBuilder::with_id(row, row_label(row)).build(app)?);
    }
    menu.append(&window.item(&devtools).item(&minimize.build(app)?).build()?)?;
    let mut help = SubmenuBuilder::with_id(app, "help", row_label("help"))
        .item(&MenuItemBuilder::with_id(GETTING_STARTED.0, GETTING_STARTED.1).build(app)?)
        .item(&MenuItemBuilder::with_id(REOPEN_ONBOARDING.0, REOPEN_ONBOARDING.1).build(app)?)
        .separator();
    for (id, label, _) in COMMUNITY {
        help = help.item(&MenuItemBuilder::with_id(id, label).build(app)?);
    }
    menu.append(&help.build()?)?;
    app.manage(MenuRows {
        ids: Mutex::new(rows),
        about: Mutex::new(AboutRow {
            label: row_label(ABOUT).to_owned(),
            comments: row_label(ABOUT_COMMENTS).to_owned(),
        }),
    });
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

/// Save As is on while the tab in front is a document that can be saved under another name.
#[tauri::command]
pub fn set_save_as_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    if let Some(file) = app.menu().and_then(|menu| menu.get("file"))
        && let Some(submenu) = file.as_submenu()
        && let Some(item) = submenu.get("file.saveAs")
        && let Some(row) = item.as_menuitem()
    {
        row.set_enabled(enabled)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The labels of `labels` that name a row of the menu, each with its row id: the renderer's
/// words, an empty label or an unknown row left out.
fn known_labels(labels: &HashMap<String, String>) -> Vec<(&'static str, &str)> {
    let mut known: Vec<_> = menu_rows()
        .filter_map(|(row, _)| {
            let label = labels.get(row)?.trim();
            (!label.is_empty()).then_some((row, label))
        })
        .collect();
    known.sort_unstable();
    known
}

/// Names the rows of the menu in the renderer's language: `labels` maps a row id (`ROWS`,
/// Settings, the community rows) to its label; rows it leaves out keep theirs. Getting Started
/// carries the checklist's progress ("Getting Started (2 of 6)").
#[tauri::command]
pub fn set_menu_labels(app: AppHandle, labels: HashMap<String, String>) -> Result<(), String> {
    let Some(menu) = app.menu() else {
        return Ok(());
    };
    let Some(rows) = app.try_state::<MenuRows>() else {
        return Ok(());
    };
    let known = known_labels(&labels);
    let label = |row: &str| {
        known
            .iter()
            .find(|(id, _)| *id == row)
            .map(|(_, label)| *label)
    };
    for (row, text) in &known {
        if *row == ABOUT || *row == ABOUT_COMMENTS {
            continue;
        }
        if let Some(item) = find_row(&menu, &rows.menu_id(row)) {
            set_row_text(&item, text).map_err(|error| error.to_string())?;
        }
    }
    let shown = rows
        .about
        .lock()
        .map(|about| about.clone())
        .unwrap_or_default();
    if let Some(about) = shown.after(label(ABOUT), label(ABOUT_COMMENTS)) {
        replace_about(&app, &menu, &rows, about).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The row `id` of `menu`: a submenu of the bar, or a row of one.
fn find_row<R: Runtime>(menu: &Menu<R>, id: &MenuId) -> Option<MenuItemKind<R>> {
    if let Some(item) = menu.get(id) {
        return Some(item);
    }
    menu.items()
        .ok()?
        .iter()
        .filter_map(MenuItemKind::as_submenu)
        .find_map(|submenu| submenu.get(id))
}

fn set_row_text<R: Runtime>(item: &MenuItemKind<R>, label: &str) -> tauri::Result<()> {
    match item {
        MenuItemKind::MenuItem(row) => row.set_text(label),
        MenuItemKind::Submenu(row) => row.set_text(label),
        MenuItemKind::Predefined(row) => row.set_text(label),
        MenuItemKind::Check(row) => row.set_text(label),
        MenuItemKind::Icon(row) => row.set_text(label),
    }
}

/// A new About row in place of the old one: the About panel takes its line from the row.
fn replace_about<R: Runtime>(
    app: &AppHandle<R>,
    menu: &Menu<R>,
    rows: &MenuRows,
    about: AboutRow,
) -> tauri::Result<()> {
    let Some(app_menu) = menu.get(APP_MENU) else {
        return Ok(());
    };
    let Some(app_menu) = app_menu.as_submenu() else {
        return Ok(());
    };
    let row = PredefinedMenuItem::about(
        app,
        Some(&about.label),
        Some(about_metadata(app, &about.comments)),
    )?;
    if let Some(MenuItemKind::Predefined(old)) = app_menu.get(&rows.menu_id(ABOUT)) {
        app_menu.remove(&old)?;
    }
    app_menu.insert(&row, 0)?;
    if let Ok(mut ids) = rows.ids.lock() {
        ids.insert(ABOUT, row.id().clone());
    }
    if let Ok(mut shown) = rows.about.lock() {
        *shown = about;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_about_row_is_made_again_only_when_its_label_or_line_changes() {
        let shown = AboutRow {
            label: "About Kition".to_owned(),
            comments: "Line".to_owned(),
        };
        assert_eq!(shown.after(None, None), None);
        assert_eq!(shown.after(Some("About Kition"), Some("Line")), None);
        assert_eq!(
            shown.after(Some("关于 Kition"), None),
            Some(AboutRow {
                label: "关于 Kition".to_owned(),
                comments: "Line".to_owned(),
            })
        );
        assert_eq!(
            shown.after(None, Some("Ligne")),
            Some(AboutRow {
                label: "About Kition".to_owned(),
                comments: "Ligne".to_owned(),
            })
        );
    }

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
    fn every_row_has_one_id_and_an_english_label() {
        let rows: Vec<_> = menu_rows().collect();
        let ids: std::collections::HashSet<_> = rows.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), rows.len(), "a row id twice: {rows:?}");
        assert!(rows.iter().all(|(_, label)| !label.trim().is_empty()));
        assert_eq!(row_label("settings.open"), "Settings…");
        assert_eq!(row_label("community:github"), "Star Kition on GitHub");
        assert_eq!(row_label("edit.selectAll"), "Select All");
        assert_eq!(row_label("unknown"), "");
    }

    #[test]
    fn the_renderer_names_every_row() {
        let renderer = include_str!("../../src/services/desktopClient/nativeMenu.ts");
        for (id, _) in menu_rows() {
            assert!(
                renderer.contains(&format!("'{id}'")),
                "src/services/desktopClient/nativeMenu.ts does not name the row {id}"
            );
        }
    }

    #[test]
    fn labels_name_known_rows_only() {
        let labels = HashMap::from([
            ("edit".to_owned(), "编辑".to_owned()),
            ("help.gettingStarted".to_owned(), "入门（2/6）".to_owned()),
            ("window:center".to_owned(), "  ".to_owned()),
            ("not.a.row".to_owned(), "Nope".to_owned()),
        ]);
        assert_eq!(
            known_labels(&labels),
            [("edit", "编辑"), ("help.gettingStarted", "入门（2/6）")]
        );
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
