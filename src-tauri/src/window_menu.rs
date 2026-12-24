//! Kition's open windows at the end of the Window menu of macOS, this process's checked. Choosing
//! another brings it to the front (`open_windows.rs`: each workspace window is its own process).

use tauri::menu::{CheckMenuItemBuilder, PredefinedMenuItem};
use tauri::{AppHandle, Manager, Runtime};

use crate::app_focus;
use crate::desktop::Desktop;
use crate::open_windows::{OpenWindow, OpenWindows, process_of_row, row_id};

/// The Window menu and its last row of its own (`menu.rs`): the windows follow it.
const WINDOW_MENU: &str = "window";
const LAST_ROW: &str = "window:minimise";

/// Joins the open windows and follows them from now on.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let shared_data_dir = app.state::<Desktop>().shared_data_dir.clone();
    let windows = match OpenWindows::join(&shared_data_dir, std::process::id()) {
        Ok(windows) => windows,
        Err(error) => return eprintln!("the Window menu lists no windows: {error}"),
    };
    app.manage(windows);
    let handle = app.clone();
    if let Err(error) = app.state::<OpenWindows>().watch(move || changed(&handle)) {
        eprintln!("the Window menu does not follow the open windows: {error}");
    }
}

/// This process's window is open, with the workspace it has now, or closed.
pub fn set_open<R: Runtime>(app: &AppHandle<R>, open: bool) {
    let Some(windows) = app.try_state::<OpenWindows>() else {
        return;
    };
    let workspace = open.then(|| app.state::<Desktop>().active_workspace());
    if let Err(error) = windows.set(workspace.as_deref()) {
        eprintln!("the Window menu does not list this window: {error}");
    }
}

/// The process ends.
pub fn leave<R: Runtime>(app: &AppHandle<R>) {
    if let Some(windows) = app.try_state::<OpenWindows>() {
        windows.leave();
    }
}

/// The row `id` was chosen: brings its window to the front. Answers whether it is a window's row.
pub fn choose<R: Runtime>(app: &AppHandle<R>, id: &str) -> bool {
    let Some(process) = process_of_row(id) else {
        return false;
    };
    if process == std::process::id() {
        crate::window::show_main(app);
    } else if let Some(windows) = app.try_state::<OpenWindows>() {
        app_focus::yield_to(process);
        if let Err(error) = windows.ask(process) {
            eprintln!("could not bring the window to the front: {error}");
        }
    }
    // The system flipped the row's check mark; and the window may be gone.
    changed(app);
    true
}

fn changed<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(windows) = handle.try_state::<OpenWindows>() else {
            return;
        };
        if windows.asked() {
            app_focus::bring_to_front(&handle);
        }
        if let Err(error) = list(&handle, &windows.list()) {
            eprintln!("the Window menu: {error}");
        }
    });
}

/// Puts `windows` after the Window menu's own rows, in place of those listed before.
fn list<R: Runtime>(app: &AppHandle<R>, windows: &[OpenWindow]) -> tauri::Result<()> {
    let Some(menu) = app.menu().and_then(|menu| menu.get(WINDOW_MENU)) else {
        return Ok(());
    };
    let Some(menu) = menu.as_submenu() else {
        return Ok(());
    };
    let rows = menu.items()?;
    let Some(last) = rows.iter().position(|row| row.id().as_ref() == LAST_ROW) else {
        return Ok(());
    };
    for _ in last + 1..rows.len() {
        menu.remove_at(last + 1)?;
    }
    if windows.is_empty() {
        return Ok(());
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    for window in windows {
        // A single `&` in a menu's text marks the next letter instead of showing.
        let label = window.label.replace('&', "&&");
        menu.append(
            &CheckMenuItemBuilder::with_id(row_id(window.process), label)
                .checked(window.process == std::process::id())
                .build(app)?,
        )?;
    }
    Ok(())
}
