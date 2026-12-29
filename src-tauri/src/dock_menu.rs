//! "Recent Workspaces" in the menu of Kition's icon in the Dock. macOS lists the open windows there
//! itself, and asks the application delegate for more (the window library's delegate has nothing to add,
//! so the answer is added to its class here, as `quit.rs` does with its question).

use std::path::{Path, PathBuf};

use crate::windows::real;
use crate::workspace::registry::Vault;

/// The menu row's id for the renderer, which names it in the interface language (`menu.rs`).
pub const RECENT: &str = "dock.recentWorkspaces";
const AT_MOST: usize = 10;

/// The workspaces of `vaults` (the last opened first) that are there and not in `open`, each with its
/// name.
fn recent(vaults: Vec<Vault>, open: &[PathBuf]) -> Vec<(String, String)> {
    let paths: Vec<String> = vaults
        .into_iter()
        .map(|vault| vault.path)
        .filter(|path| Path::new(path).is_dir() && !open.contains(&real(Path::new(path))))
        .take(AT_MOST)
        .collect();
    let shown = paths.iter().map(|path| (path.clone(), path.clone()));
    let names = crate::open_windows::labelled(shown.collect());
    let name = |path: String| {
        let (_, name) = names.iter().find(|(named, _)| *named == path)?;
        Some((path, name.clone()))
    };
    paths.into_iter().filter_map(name).collect()
}

#[cfg(target_os = "macos")]
pub use system::{name, start};

#[cfg(target_os = "macos")]
mod system {
    use std::path::Path;
    use std::sync::{Mutex, OnceLock, PoisonError};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, ProtocolObject, Sel};
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
    use objc2_foundation::NSString;
    use tauri::{AppHandle, Manager};
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

    use super::recent;
    use crate::windows::{Windows, real};
    use crate::{app_focus, quit, workspace_window};

    /// What the menu asks of Kition.
    struct Dock {
        recent: Box<dyn Fn() -> Vec<(String, String)> + Send + Sync>,
        open: Box<dyn Fn(String) + Send + Sync>,
    }

    static DOCK: OnceLock<Dock> = OnceLock::new();
    static LABEL: Mutex<Option<String>> = Mutex::new(None);

    /// Names the row in the interface language.
    pub fn name(label: &str) {
        *LABEL.lock().unwrap_or_else(PoisonError::into_inner) = Some(label.to_owned());
    }

    /// The menu macOS shows above its own rows: one row that opens the recent workspaces, or none.
    extern "C-unwind" fn dock_menu(delegate: &AnyObject, _: Sel, _: *mut AnyObject) -> *mut NSMenu {
        let workspaces = DOCK.get().map(|dock| (dock.recent)()).unwrap_or_default();
        let Some(mtm) = MainThreadMarker::new().filter(|_| !workspaces.is_empty()) else {
            return std::ptr::null_mut();
        };
        let list = NSMenu::new(mtm);
        for (path, name) in workspaces {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(&name));
            // SAFETY: the delegate has the action (`add_menu`) and lives as long as the app; the path is
            // what the action reads.
            unsafe {
                item.setTarget(Some(delegate));
                item.setAction(Some(sel!(kitionOpenRecent:)));
                item.setRepresentedObject(Some(&NSString::from_str(&path)));
            }
            list.addItem(&item);
        }
        let label = LABEL
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| crate::menu::row_label(super::RECENT).to_owned());
        let head = NSMenuItem::new(mtm);
        head.setTitle(&NSString::from_str(&label));
        head.setSubmenu(Some(&list));
        let menu = NSMenu::new(mtm);
        menu.addItem(&head);
        Retained::autorelease_return(menu)
    }

    extern "C-unwind" fn open_recent(_: &AnyObject, _: Sel, sender: *mut AnyObject) {
        // SAFETY: AppKit calls the action with the menu item chosen, which `dock_menu` made.
        let item = unsafe { sender.as_ref() }.and_then(|item| item.downcast_ref::<NSMenuItem>());
        let path = item
            .and_then(NSMenuItem::representedObject)
            .and_then(|path| path.downcast::<NSString>().ok());
        if let (Some(dock), Some(path)) = (DOCK.get(), path) {
            (dock.open)(path.to_string());
        }
    }

    /// Adds the Dock's menu to the delegate class `class`; answers whether it took it.
    fn add_menu(class: &AnyClass) -> bool {
        type Menu = extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> *mut NSMenu;
        type Action = extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject);
        let (menu, action): (Menu, Action) = (dock_menu, open_recent);
        let class = std::ptr::from_ref(class).cast_mut();
        // SAFETY: the functions have the arguments and the results the type encodings name (objects, and
        // an object or nothing), which is what AppKit calls them with.
        unsafe {
            let menu = std::mem::transmute::<Menu, Imp>(menu);
            let action = std::mem::transmute::<Action, Imp>(action);
            let opens = objc2::ffi::class_addMethod(
                class,
                sel!(kitionOpenRecent:),
                action,
                c"v@:@".as_ptr(),
            );
            let shows = objc2::ffi::class_addMethod(
                class,
                sel!(applicationDockMenu:),
                menu,
                c"@@:@".as_ptr(),
            );
            opens.as_bool() && shows.as_bool()
        }
    }

    /// Answers for the Dock's menu from now on. Runs on the main thread, once the app launched.
    pub fn start(app: &AppHandle) {
        let (lists, opens) = (app.clone(), app.clone());
        let _ = DOCK.set(Dock {
            recent: Box::new(move || {
                let windows = lists.state::<Windows>();
                let shown = windows.on_screen();
                let open: Vec<_> = shown
                    .iter()
                    .map(|desktop| real(Path::new(&desktop.active_workspace())))
                    .collect();
                let vaults = windows.shared.registry().list().vaults;
                recent(vaults, &open)
            }),
            open: Box::new(move |path| open(&opens, path)),
        });
        let taken = MainThreadMarker::new().is_some_and(|mtm| {
            let app = NSApplication::sharedApplication(mtm);
            let Some(delegate) = app.delegate() else {
                return false;
            };
            let object: &AnyObject = delegate.as_ref();
            let added = add_menu(object.class());
            // The app asks a new delegate what it can answer; it asked this one before.
            app.setDelegate(None);
            app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            added
        });
        if !taken {
            eprintln!("the Dock will not list the recent workspaces");
        }
    }

    fn open(app: &AppHandle, path: String) {
        app_focus::activate_app();
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            quit::QUIT.idle().await;
            let windows = app.state::<Windows>();
            let opened = workspace_window::open(&windows, &app, &path, None, None).await;
            if let Err(error) = opened {
                // No page asked for it: the system's own dialog tells the person.
                app.dialog()
                    .message(format!("{path}\n\n{error}"))
                    .title("Kition")
                    .kind(MessageDialogKind::Error)
                    .show(|_| {});
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use objc2::runtime::{ClassBuilder, NSObject, NSObjectProtocol};
        use objc2::{ClassType, msg_send};

        use super::*;

        /// A delegate class without the menu, like the window library's.
        #[test]
        fn the_delegate_gives_the_dock_menu() {
            let class = ClassBuilder::new(c"KitionDockTestDelegate", NSObject::class())
                .map(ClassBuilder::register);
            let Some(class) = class else {
                panic!("the test's class is there already");
            };
            // SAFETY: a plain subclass of NSObject, made with alloc and init.
            let delegate: Retained<NSObject> = unsafe { msg_send![class, new] };
            assert!(!delegate.respondsToSelector(sel!(applicationDockMenu:)));
            assert!(add_menu(class));
            assert!(delegate.respondsToSelector(sel!(applicationDockMenu:)));
            assert!(delegate.respondsToSelector(sel!(kitionOpenRecent:)));

            // Without a recent workspace the menu has no row of Kition's. (A test runs beside the main
            // thread, where no menu can be made.)
            let _ = DOCK.set(Dock {
                recent: Box::new(Vec::new),
                open: Box::new(|_| {}),
            });
            let sender: *mut AnyObject = std::ptr::null_mut();
            // SAFETY: the method added above, with the arguments AppKit gives it.
            let menu: Option<Retained<NSMenu>> =
                unsafe { msg_send![&*delegate, applicationDockMenu: sender] };
            assert!(menu.is_none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_workspaces_are_the_latest_first_without_open_and_missing_ones() -> std::io::Result<()>
    {
        let data = tempfile::tempdir()?;
        let vault = |name: &str| -> std::io::Result<Vault> {
            let path = data.path().join(name);
            std::fs::create_dir_all(&path)?;
            Ok(Vault {
                path: path.to_string_lossy().into_owned(),
                name: String::new(),
                added_at: String::new(),
                last_opened_at: String::new(),
            })
        };
        let gone = Vault {
            path: data.path().join("gone").to_string_lossy().into_owned(),
            ..vault("there")?
        };
        let vaults = vec![
            vault("zeta")?,
            vault("open")?,
            gone,
            vault("a/site")?,
            vault("b/site")?,
        ];
        let open = [real(&data.path().join("open"))];
        let names: Vec<String> = recent(vaults, &open)
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        let site = |parent: &str| format!("site \u{2014} {}", data.path().join(parent).display());
        assert_eq!(names, ["zeta".to_owned(), site("a"), site("b")]);

        let many: std::io::Result<Vec<Vault>> =
            (0..12).map(|number| vault(&format!("n{number}"))).collect();
        assert_eq!(recent(many?, &open).len(), AT_MOST);
        assert_eq!(recent(Vec::new(), &open), []);
        Ok(())
    }
}
