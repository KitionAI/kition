//! The native application menu.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use tauri::menu::{
    AboutMetadata, AboutMetadataBuilder, Menu, MenuEvent, MenuId, MenuItemBuilder, MenuItemKind,
    PredefinedMenuItem, SubmenuBuilder,
};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::windows::{Here, Windows};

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
/// Tells a page that agreed to Quit that Kition stays open after all (no row of the menu).
pub const QUIT_STAYS: &str = "quit-stays";
/// Tells the page that Kition does not quit, as a file is still being saved (no row of the menu).
pub const STILL_SAVING: &str = "quit.stillSaving";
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
/// The Help menu's rows above the community, in order, each with its English label. Every one goes
/// to the renderer (`src/app/Shell.tsx`, `src/features/support/helpActions.ts`), which also offers
/// each in the command palette, so Windows and Linux, which have no menu bar, reach them too:
/// Getting Started (the checklist; its label shows the progress, which the renderer sets with
/// `set_menu_labels`), Keyboard Shortcuts (Settings › Keyboard shortcuts), Send Feedback (the
/// feedback dialog), Reopen Onboarding (back to the launcher's sample entry, the checklist shown
/// again), Documentation and Changelog (Kition's repository, in the system's browser).
const HELP: [(&str, &str); 6] = [
    GETTING_STARTED,
    ("help.keyboardShortcuts", "Keyboard Shortcuts"),
    ("help.sendFeedback", "Send Feedback…"),
    REOPEN_ONBOARDING,
    ("help.documentation", "Documentation"),
    ("help.changelog", "Changelog"),
];
const GETTING_STARTED: (&str, &str) = ("help.gettingStarted", "Getting Started");
const REOPEN_ONBOARDING: (&str, &str) = ("help.reopenOnboarding", "Reopen Onboarding…");
/// The Help menu's last row, below the community: checks for an update and shows Settings › Updates.
const CHECK_FOR_UPDATES: (&str, &str) = ("help.checkForUpdates", "Check for Updates…");
const COMMUNITY_ADDRESSES: &str = include_str!("../../src/features/community/community-links.json");
/// The renderer action sent after "Star Kition on GitHub" opened the page: the renderer's star
/// prompt (`src/features/starPrompt/`) takes it as an answer and never asks again.
const STARRED_ON_GITHUB: (&str, &str) = ("community:github", "community.github");

/// The Edit menu's steps on a document, each with its shortcut. macOS has rows of its own for them,
/// which act on the text field with the keyboard, in a document the kit's hidden one; so these go
/// to the page, which has the kit run them (`src-tauri/src/edit_menu.rs`, `src/lib/editMenu.ts`).
/// Cut, Copy and Paste are macOS's: they reach a kit as the events of the clipboard.
const EDIT_STEPS: [(&str, &str); 3] = [
    ("edit.undo", "CmdOrCtrl+Z"),
    ("edit.redo", "CmdOrCtrl+Shift+Z"),
    ("edit.selectAll", "CmdOrCtrl+A"),
];

/// The menu's other rows a person reads: each row's id and its English label. The menu is built
/// with these labels; the renderer then names every row in the interface language, and again when
/// the language changes, through `set_menu_labels` (`src/services/desktopClient/nativeMenu.ts`
/// lists the same ids). The rows macOS makes (About, Services, Hide, Copy, ...) have an id of
/// their own, which `MenuRows` keeps.
const ROWS: [(&str, &str); 25] = [
    (ABOUT, "About Kition Desktop"),
    (
        ABOUT_CREDITS,
        "Documents, data tables, and AI agents in one workspace.",
    ),
    (
        ABOUT_COPYRIGHT,
        "Copyright \u{a9} 2026 the Kition authors. Licensed under the Apache License 2.0.",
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
    // Not in the menu bar, but in the menu of the icon in the Dock (`dock_menu.rs`).
    (crate::dock_menu::RECENT, "Recent Workspaces"),
];
/// The About row, and the two lines of the About panel: the line under the name (the panel's
/// credits, the field macOS shows) and the copyright. The panel is made with the row, so a new
/// line means a new row.
const ABOUT: &str = "app.about";
const ABOUT_CREDITS: &str = "app.aboutCredits";
const ABOUT_COPYRIGHT: &str = "app.aboutCopyright";
/// The app menu, whose first row is About.
const APP_MENU: &str = "app";

/// Every row the renderer names, with its English label: `ROWS`, Settings, the Help rows and the
/// community rows.
fn menu_rows() -> impl Iterator<Item = (&'static str, &'static str)> {
    ROWS.into_iter()
        .chain([(SETTINGS.0, SETTINGS.1)])
        .chain(HELP)
        .chain([CHECK_FOR_UPDATES])
        .chain(COMMUNITY.iter().map(|(id, label, _)| (*id, *label)))
}

/// The Help menu from top to bottom, a separator as `None`: Kition's help, then the community (its
/// four rows unchanged), then Check for Updates.
fn help_menu() -> Vec<Option<&'static str>> {
    HELP.iter()
        .map(|(id, _)| Some(*id))
        .chain([None])
        .chain(COMMUNITY.iter().map(|(id, _, _)| Some(*id)))
        .chain([None, Some(CHECK_FOR_UPDATES.0)])
        .collect()
}

/// The English label of row `id`.
pub fn row_label(id: &str) -> &'static str {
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

/// The About row's label and the About panel's two lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AboutRow {
    label: String,
    credits: String,
    copyright: String,
}

impl AboutRow {
    /// The row in English, as `build` makes it.
    fn english() -> AboutRow {
        AboutRow {
            label: row_label(ABOUT).to_owned(),
            credits: row_label(ABOUT_CREDITS).to_owned(),
            copyright: row_label(ABOUT_COPYRIGHT).to_owned(),
        }
    }

    /// The row after `label` (the row's id to its label; a row it leaves out keeps its text), or
    /// `None` when the row already shows it: the row is made again only when its label or one of
    /// its lines changes.
    fn after<'a>(&self, label: impl Fn(&str) -> Option<&'a str>) -> Option<AboutRow> {
        let next = AboutRow {
            label: label(ABOUT).unwrap_or(&self.label).to_owned(),
            credits: label(ABOUT_CREDITS).unwrap_or(&self.credits).to_owned(),
            copyright: label(ABOUT_COPYRIGHT).unwrap_or(&self.copyright).to_owned(),
        };
        (next != *self).then_some(next)
    }
}

impl MenuRows {
    /// The id of the live row `row`: the one macOS gave a row it makes, else the row id.
    fn menu_id(&self, row: &str) -> MenuId {
        self.ids
            .lock()
            .ok()
            .and_then(|ids| ids.get(row).cloned())
            .unwrap_or_else(|| MenuId::new(row))
    }

    /// What the About row shows now.
    fn about(&self) -> AboutRow {
        self.about
            .lock()
            .map(|about| about.clone())
            .unwrap_or_default()
    }

    /// The About row `id` that now shows `about`, in place of the old one.
    fn record_about(&self, id: MenuId, about: AboutRow) {
        if let Ok(mut ids) = self.ids.lock() {
            ids.insert(ABOUT, id);
        }
        if let Ok(mut shown) = self.about.lock() {
            *shown = about;
        }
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

/// The About panel of `about`. macOS shows the copyright and the credits; it has no comments.
fn about_metadata<R: Runtime>(app: &AppHandle<R>, about: &AboutRow) -> AboutMetadata<'static> {
    AboutMetadataBuilder::new()
        .name(Some("Kition Desktop"))
        .version(Some(app.package_info().version.to_string()))
        .copyright(Some(about.copyright.clone()))
        .credits(Some(about.credits.clone()))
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
            Some(about_metadata(app, &AboutRow::english())),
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
    let [undo, redo, select_all] = EDIT_STEPS.map(|(row, shortcut)| {
        MenuItemBuilder::with_id(row, row_label(row))
            .accelerator(shortcut)
            .build(app)
    });
    let cut = PredefinedMenuItem::cut(app, text("edit.cut"));
    let copy = PredefinedMenuItem::copy(app, text("edit.copy"));
    let paste = PredefinedMenuItem::paste(app, text("edit.paste"));
    let edit = SubmenuBuilder::with_id(app, "edit", row_label("edit"))
        .item(&undo?)
        .item(&redo?)
        .separator()
        .item(&system_row(&mut rows, "edit.cut", cut)?)
        .item(&system_row(&mut rows, "edit.copy", copy)?)
        .item(&system_row(&mut rows, "edit.paste", paste)?)
        .separator()
        .item(&select_all?);
    menu.append(&edit.build()?)?;
    let devtools = MenuItemBuilder::with_id(
        "window:toggle-devtools",
        row_label("window:toggle-devtools"),
    )
    .accelerator("Alt+CmdOrCtrl+I")
    .build(app)?;
    let minimize = MenuItemBuilder::with_id("window:minimise", row_label("window:minimise"))
        .accelerator("CmdOrCtrl+M");
    // macOS lists Kition's open windows after these rows (`lists_windows`).
    let mut window = SubmenuBuilder::with_id(app, "window", row_label("window"));
    for row in ["window:center", "window:fullscreen", RELOAD_WINDOW] {
        window = window.item(&MenuItemBuilder::with_id(row, row_label(row)).build(app)?);
    }
    menu.append(&window.item(&devtools).item(&minimize.build(app)?).build()?)?;
    let mut help = SubmenuBuilder::with_id(app, "help", row_label("help"));
    for row in help_menu() {
        help = match row {
            Some(id) => help.item(&MenuItemBuilder::with_id(id, row_label(id)).build(app)?),
            None => help.separator(),
        };
    }
    menu.append(&help.build()?)?;
    app.manage(MenuRows {
        ids: Mutex::new(rows),
        about: Mutex::new(AboutRow::english()),
    });
    Ok(Some(menu))
}

/// Has macOS list the open windows in the Window menu, and in the menu of the icon in the Dock. Only
/// once the menu bar is the app's.
#[cfg(target_os = "macos")]
pub fn lists_windows<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    if let Some(menu) = app.menu().and_then(|menu| menu.get("window"))
        && let Some(menu) = menu.as_submenu()
    {
        menu.set_as_windows_menu_for_nsapp()?;
    }
    Ok(())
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
    if let Some((row, _)) = EDIT_STEPS.iter().find(|(row, _)| *row == id) {
        return Some(MenuAction::Renderer(row));
    }
    if let Some((row, _)) = HELP
        .iter()
        .chain([&CHECK_FOR_UPDATES])
        .find(|(row, _)| *row == id)
    {
        return Some(MenuAction::Renderer(row));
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

/// Whether `action` opens the window when none is open, and reaches its page once it runs: every
/// row of the Help menu but the community's (those open their address without a window).
pub fn opens_window(action: &str) -> bool {
    HELP.iter()
        .chain([&CHECK_FOR_UPDATES])
        .any(|(row, _)| *row == action)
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

/// Sends the page of the front window an action.
pub fn emit_renderer_action<R: Runtime>(app: &AppHandle<R>, action: &str) {
    if let Some(front) = app.state::<Windows>().front() {
        let payload = serde_json::json!({ "action": action });
        let _ = app.emit_to(&front.label, MENU_EVENT, payload);
    }
}

/// Sends every page an action.
pub fn emit_to_every_page<R: Runtime>(app: &AppHandle<R>, action: &str) {
    let _ = app.emit(MENU_EVENT, serde_json::json!({ "action": action }));
}

/// Save As is on while the tab in front is a document that can be saved under another name, in the
/// window in front.
#[tauri::command]
pub fn set_save_as_enabled(app: AppHandle, here: Here, enabled: bool) {
    here.save_as.store(enabled, Ordering::Relaxed);
    crate::window::front_changed(&app);
}

/// Whether Save As has something to save in the window in front.
fn saves_as(windows: &Windows) -> bool {
    let front = windows.on_screen().into_iter().next();
    front.is_some_and(|desktop| desktop.save_as.load(Ordering::Relaxed))
}

/// The menu bar is the front window's. Runs on the main thread.
pub fn follow_front<R: Runtime>(app: &AppHandle<R>) {
    let enabled = saves_as(&app.state::<Windows>());
    if let Some(file) = app.menu().and_then(|menu| menu.get("file"))
        && let Some(submenu) = file.as_submenu()
        && let Some(item) = submenu.get("file.saveAs")
        && let Some(row) = item.as_menuitem()
    {
        let _ = row.set_enabled(enabled);
    }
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

/// The live rows of a menu, by the id each has in it.
trait MenuText {
    /// Sets the text of the row `id`.
    fn set_text(&mut self, id: &MenuId, label: &str) -> Result<(), String>;
    /// Puts a new About row showing `about` in place of the row `old`, and gives its id (`None`
    /// when the menu has no app menu).
    fn replace_about(&mut self, old: &MenuId, about: &AboutRow) -> Result<Option<MenuId>, String>;
}

/// Names the rows of `menu` after `labels` (a row id to its label; rows it leaves out keep
/// theirs), each row by the id it has in the menu (`rows`), the About row and its panel's lines
/// included.
fn apply_labels(
    menu: &mut impl MenuText,
    rows: &MenuRows,
    labels: &HashMap<String, String>,
) -> Result<(), String> {
    let known = known_labels(labels);
    for (row, text) in &known {
        if [ABOUT, ABOUT_CREDITS, ABOUT_COPYRIGHT].contains(row) {
            continue;
        }
        menu.set_text(&rows.menu_id(row), text)?;
    }
    let label = |row: &str| {
        known
            .iter()
            .find(|(id, _)| *id == row)
            .map(|(_, label)| *label)
    };
    if let Some(about) = rows.about().after(label)
        && let Some(id) = menu.replace_about(&rows.menu_id(ABOUT), &about)?
    {
        rows.record_about(id, about);
    }
    Ok(())
}

/// The menu bar of the app.
struct AppMenu<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    menu: Menu<R>,
}

impl<R: Runtime> MenuText for AppMenu<'_, R> {
    fn set_text(&mut self, id: &MenuId, label: &str) -> Result<(), String> {
        match find_row(&self.menu, id) {
            Some(item) => set_row_text(&item, label).map_err(|error| error.to_string()),
            None => Ok(()),
        }
    }

    fn replace_about(&mut self, old: &MenuId, about: &AboutRow) -> Result<Option<MenuId>, String> {
        replace_about(self.app, &self.menu, old, about).map_err(|error| error.to_string())
    }
}

/// Names the rows of the menu in the renderer's language: `labels` maps a row id (`ROWS`,
/// Settings, the community rows) to its label; rows it leaves out keep theirs. Getting Started
/// carries the checklist's progress ("Getting Started (2 of 6)").
#[tauri::command]
pub fn set_menu_labels(app: AppHandle, labels: HashMap<String, String>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(label) = labels.get(crate::dock_menu::RECENT) {
        crate::dock_menu::name(label);
    }
    let Some(menu) = app.menu() else {
        return Ok(());
    };
    let Some(rows) = app.try_state::<MenuRows>() else {
        return Ok(());
    };
    apply_labels(&mut AppMenu { app: &app, menu }, rows.inner(), &labels)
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

/// A new About row in place of the row `old`: the About panel takes its line from the row.
fn replace_about<R: Runtime>(
    app: &AppHandle<R>,
    menu: &Menu<R>,
    old: &MenuId,
    about: &AboutRow,
) -> tauri::Result<Option<MenuId>> {
    let Some(app_menu) = menu.get(APP_MENU) else {
        return Ok(None);
    };
    let Some(app_menu) = app_menu.as_submenu() else {
        return Ok(None);
    };
    let row = PredefinedMenuItem::about(app, Some(&about.label), Some(about_metadata(app, about)))?;
    if let Some(MenuItemKind::Predefined(old)) = app_menu.get(old) {
        app_menu.remove(&old)?;
    }
    app_menu.insert(&row, 0)?;
    Ok(Some(row.id().clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows `build` gets from macOS (`system_row`): each has an id macOS gave it, not its row id.
    const SYSTEM_ROWS: [&str; 8] = [
        ABOUT,
        "app.services",
        "app.hide",
        "app.hideOthers",
        "app.showAll",
        "edit.cut",
        "edit.copy",
        "edit.paste",
    ];

    /// The menu as `build` makes it: its live rows by the id each has in the menu, each row's
    /// text readable. What `apply_labels` names.
    struct BuiltMenu {
        text: HashMap<MenuId, String>,
        /// The id macOS gave each row it makes, as this menu knows it.
        native: HashMap<&'static str, MenuId>,
        about_id: MenuId,
        about: AboutRow,
        about_made: usize,
    }

    impl BuiltMenu {
        /// The menu, and the `MenuRows` `build` keeps for it.
        fn new() -> (BuiltMenu, MenuRows) {
            let native: HashMap<_, _> = SYSTEM_ROWS
                .iter()
                .enumerate()
                .map(|(n, row)| (*row, MenuId::new(format!("macos-{n}"))))
                .collect();
            let id = |row: &str| native.get(row).cloned().unwrap_or_else(|| MenuId::new(row));
            let menu = BuiltMenu {
                text: menu_rows()
                    .filter(|(row, _)| ![ABOUT, ABOUT_CREDITS, ABOUT_COPYRIGHT].contains(row))
                    .map(|(row, label)| (id(row), label.to_owned()))
                    .collect(),
                about_id: id(ABOUT),
                about: AboutRow::english(),
                about_made: 0,
                native: native.clone(),
            };
            let rows = MenuRows {
                ids: Mutex::new(native),
                about: Mutex::new(AboutRow::english()),
            };
            (menu, rows)
        }

        /// The text of row `row`, read from the live row by the id this menu gave it.
        fn read(&self, row: &str) -> &str {
            match row {
                ABOUT => &self.about.label,
                ABOUT_CREDITS => &self.about.credits,
                ABOUT_COPYRIGHT => &self.about.copyright,
                _ => {
                    let id = self
                        .native
                        .get(row)
                        .cloned()
                        .unwrap_or_else(|| MenuId::new(row));
                    self.text.get(&id).map_or("", String::as_str)
                }
            }
        }
    }

    impl MenuText for BuiltMenu {
        fn set_text(&mut self, id: &MenuId, label: &str) -> Result<(), String> {
            let text = self.text.get_mut(id).ok_or(format!("no row {id:?}"))?;
            *text = label.to_owned();
            Ok(())
        }

        fn replace_about(
            &mut self,
            old: &MenuId,
            about: &AboutRow,
        ) -> Result<Option<MenuId>, String> {
            if *old != self.about_id {
                return Err(format!("no About row {old:?}"));
            }
            self.about_made += 1;
            self.about_id = MenuId::new(format!("about-{}", self.about_made));
            self.about = about.clone();
            Ok(Some(self.about_id.clone()))
        }
    }

    fn labels(rows: &[(&str, String)]) -> HashMap<String, String> {
        rows.iter()
            .map(|(row, label)| ((*row).to_owned(), label.clone()))
            .collect()
    }

    #[test]
    fn naming_the_menu_gives_each_row_its_own_label() -> Result<(), String> {
        let (mut menu, rows) = BuiltMenu::new();
        let named: Vec<_> = menu_rows()
            .map(|(row, _)| (row, format!("{row} in another language")))
            .collect();
        // The rows macOS makes are found by the ids it gave them (`edit.cut` is `macos-5`).
        apply_labels(&mut menu, &rows, &labels(&named))?;
        for (row, label) in &named {
            assert_eq!(menu.read(row), label, "row {row}");
        }
        assert_eq!(menu.about_made, 1);
        assert_eq!(
            rows.menu_id(ABOUT),
            menu.about_id,
            "the new About row's id is kept"
        );

        apply_labels(&mut menu, &rows, &labels(&named))?;
        assert_eq!(
            menu.about_made, 1,
            "the About row is made again only on a change"
        );

        apply_labels(
            &mut menu,
            &rows,
            &labels(&[
                ("edit", "编辑".to_owned()),
                (ABOUT_COPYRIGHT, "版权所有".to_owned()),
                ("window:center", "  ".to_owned()),
                ("not.a.row", "Nope".to_owned()),
            ]),
        )?;
        assert_eq!(menu.read("edit"), "编辑");
        assert_eq!(menu.read(ABOUT_COPYRIGHT), "版权所有");
        assert_eq!(menu.read(ABOUT), "app.about in another language");
        assert_eq!(
            menu.read("window:center"),
            "window:center in another language"
        );
        assert_eq!(menu.about_made, 2);
        Ok(())
    }

    #[test]
    fn rows_left_out_keep_their_english_label() -> Result<(), String> {
        let (mut menu, rows) = BuiltMenu::new();
        apply_labels(&mut menu, &rows, &labels(&[("file", "Fichier".to_owned())]))?;
        assert_eq!(menu.read("file"), "Fichier");
        assert_eq!(menu.read("file.saveAs"), "Save As…");
        assert_eq!(menu.read(ABOUT_CREDITS), row_label(ABOUT_CREDITS));
        assert_eq!(menu.about_made, 0);
        Ok(())
    }

    #[test]
    fn the_renderers_english_is_the_menus_english() {
        let renderer = include_str!("../../src/services/desktopClient/nativeMenu.ts");
        let locale = |namespace: &str| -> serde_json::Value {
            let text = match namespace {
                "common" => include_str!("../../src/i18n/locales/en-US/common.json"),
                "workspace" => include_str!("../../src/i18n/locales/en-US/workspace.json"),
                other => panic!("nativeMenu.ts reads the namespace {other}"),
            };
            serde_json::from_str(text).unwrap_or_default()
        };
        let mut named = 0;
        for line in renderer.lines() {
            let parts: Vec<_> = line.trim().split('\'').collect();
            let [_, row, separator, key, _] = parts.as_slice() else {
                continue;
            };
            if separator.trim() != ":" {
                continue;
            }
            let Some((namespace, key)) = key.split_once(':') else {
                continue;
            };
            let english = key
                .split('.')
                .fold(&locale(namespace), |value, part| &value[part])
                .as_str()
                .map(str::to_owned);
            assert_eq!(
                english.as_deref(),
                Some(row_label(row)),
                "row {row}: the renderer's {namespace}:{key} and menu.rs differ"
            );
            named += 1;
        }
        assert_eq!(named, menu_rows().count());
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
    fn undo_redo_and_select_all_go_to_the_page_with_their_shortcuts() {
        assert_eq!(
            EDIT_STEPS,
            [
                ("edit.undo", "CmdOrCtrl+Z"),
                ("edit.redo", "CmdOrCtrl+Shift+Z"),
                ("edit.selectAll", "CmdOrCtrl+A"),
            ]
        );
        let page = include_str!("../../src/lib/editMenu.ts");
        for (row, _) in EDIT_STEPS {
            assert_eq!(action_for(row), Some(MenuAction::Renderer(row)));
            assert!(
                page.contains(&format!("'{row}'")),
                "src/lib/editMenu.ts does not run the row {row}"
            );
            assert!(!opens_window(row), "{row}");
        }
        for row in ["edit.cut", "edit.copy", "edit.paste"] {
            assert_eq!(action_for(row), None, "{row}");
        }
    }

    #[test]
    fn undo_redo_and_select_all_follow_the_language() -> Result<(), String> {
        let (mut menu, rows) = BuiltMenu::new();
        let french = [
            ("edit.undo", "Annuler"),
            ("edit.redo", "Rétablir"),
            ("edit.selectAll", "Tout sélectionner"),
        ];
        apply_labels(
            &mut menu,
            &rows,
            &labels(&french.map(|(row, label)| (row, label.to_owned()))),
        )?;
        for (row, label) in french {
            assert_eq!(rows.menu_id(row), MenuId::new(row));
            assert_eq!(menu.read(row), label);
        }
        assert_eq!(menu.read("edit.copy"), "Copy");
        Ok(())
    }

    #[test]
    fn save_as_follows_the_window_in_front() {
        let data = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let windows = crate::windows::tests::kition(data.path(), &["main", "workspace-1"]);
        let set = |label: &str, enabled: bool| {
            let desktop = windows.of(label).unwrap_or_else(|| panic!("no {label}"));
            desktop.save_as.store(enabled, Ordering::Relaxed);
        };
        set("main", true);
        assert!(!saves_as(&windows), "no window is on the screen");
        windows.in_front("main");
        assert!(saves_as(&windows));
        windows.in_front("workspace-1");
        assert!(!saves_as(&windows));
        set("workspace-1", true);
        set("main", false);
        assert!(saves_as(&windows));
        windows.remove("workspace-1");
        assert!(!saves_as(&windows));
    }

    #[test]
    fn every_help_row_but_the_community_opens_the_window() {
        for row in [
            "help.keyboardShortcuts",
            "help.sendFeedback",
            "help.documentation",
            "help.changelog",
            "help.checkForUpdates",
        ] {
            assert!(opens_window(row), "{row}");
        }
        for (row, _, _) in COMMUNITY {
            assert!(!opens_window(row), "{row}");
        }
        assert!(!opens_window(SETTINGS.0));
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
    fn help_menu_lists_help_then_the_community_then_updates() {
        let labels: Vec<_> = help_menu()
            .into_iter()
            .map(|row| row.map_or("---", row_label))
            .collect();
        assert_eq!(
            labels,
            [
                "Getting Started",
                "Keyboard Shortcuts",
                "Send Feedback…",
                "Reopen Onboarding…",
                "Documentation",
                "Changelog",
                "---",
                "Join the Discord",
                "Kition on Reddit",
                "Star Kition on GitHub",
                "Sponsor Kition",
                "---",
                "Check for Updates…",
            ]
        );
        for id in [
            "help.keyboardShortcuts",
            "help.sendFeedback",
            "help.documentation",
            "help.changelog",
            "help.checkForUpdates",
        ] {
            assert_eq!(action_for(id), Some(MenuAction::Renderer(id)), "{id}");
        }
        assert_eq!(action_for("help.other"), None);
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
