//! Undo, Redo and Select All of the macOS Edit menu. The page runs them (`src/lib/editMenu.ts`):
//! macOS's own rows act on the text field with the keyboard, which in a document is the kit's
//! hidden one. While something other than the page has the keyboard (the name field of a save panel,
//! the developer tools), they act there, as macOS's own rows do.

use objc2::runtime::Sel;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSView, NSWindow};
use tauri::webview::PlatformWebview;
use tauri::{AppHandle, Manager, Runtime};

use crate::menu;
use crate::windows::Windows;

/// What macOS calls the step of the menu action `action`.
fn selector(action: &str) -> Option<Sel> {
    match action {
        "edit.undo" => Some(sel!(undo:)),
        "edit.redo" => Some(sel!(redo:)),
        "edit.selectAll" => Some(sel!(selectAll:)),
        _ => None,
    }
}

/// Runs `action` where the keyboard is; answers whether it is one of the three. A shortcut comes
/// here only when the page left its key alone: the web view hands no other key to the menu.
pub fn run<R: Runtime>(app: &AppHandle<R>, action: &'static str) -> bool {
    let Some(step) = selector(action) else {
        return false;
    };
    let front = app.state::<Windows>().front();
    let Some(window) = front.and_then(|desktop| desktop.window(app)) else {
        run_in_front(step);
        return true;
    };
    let page = app.clone();
    let asked = window.with_webview(move |webview| {
        if page_has_keyboard(&webview) {
            menu::emit_renderer_action(&page, action);
        } else {
            run_in_front(step);
        }
    });
    if let Err(error) = asked {
        eprintln!("the Edit menu: {error}");
    }
    true
}

/// Sends `step` to what has the keyboard, as a row of macOS's own does.
fn run_in_front(step: Sel) {
    if let Some(mtm) = MainThreadMarker::new() {
        // SAFETY: AppKit's own actions, which take any sender; without a target, the first object
        // from the keyboard's on that has the action runs it.
        unsafe { NSApplication::sharedApplication(mtm).sendAction_to_from(step, None, None) };
    }
}

/// Whether the keyboard is the page's: its window is the one in use, and no view beside the page
/// (the developer tools) has it.
fn page_has_keyboard(webview: &PlatformWebview) -> bool {
    // SAFETY: Tauri hands out live pointers to the web view and its window for the duration of
    // `with_webview`, which runs on the main thread.
    let (page, window) = unsafe {
        (
            webview.inner().cast::<NSView>().as_ref(),
            webview.ns_window().cast::<NSWindow>().as_ref(),
        )
    };
    let (Some(page), Some(window)) = (page, window) else {
        return true;
    };
    if !window.isKeyWindow() {
        return false;
    }
    match window
        .firstResponder()
        .map(|first| first.downcast::<NSView>())
    {
        Some(Ok(view)) => view.isDescendantOf(page) || page.isDescendantOf(&view),
        // The window itself: nothing in it was clicked yet.
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_steps_are_macos_actions_too() {
        assert_eq!(selector("edit.undo"), Some(sel!(undo:)));
        assert_eq!(selector("edit.redo"), Some(sel!(redo:)));
        assert_eq!(selector("edit.selectAll"), Some(sel!(selectAll:)));
        for action in ["edit.copy", "file.saveAs", "quit", ""] {
            assert_eq!(selector(action), None, "{action}");
        }
    }
}
