//! Quitting from outside Kition on macOS: Quit in the Dock, logging out, restarting, shutting down.
//! The system asks the application delegate whether the app may end and waits for its answer. The
//! window library's delegate does not take that question, so it is added to its class here. The
//! page is asked as for the menu's Quit (`src/services/desktopLeave.ts`): documents that are not
//! saved keep Kition open until the person decides.

#[cfg(any(target_os = "macos", test))]
use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Runtime};

/// A question of the system that waits for its answer, and whether the page heard it.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Waiting {
    Unheard,
    Heard,
}

#[cfg(any(target_os = "macos", test))]
struct SystemQuit(Mutex<Option<Waiting>>);

#[cfg(any(target_os = "macos", test))]
impl SystemQuit {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Option<Waiting>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The system asks. Answers whether this is a new question: one that waits is not asked twice.
    fn ask(&self) -> bool {
        let mut state = self.state();
        let new = state.is_none();
        state.get_or_insert(Waiting::Unheard);
        new
    }

    /// The page took the question and will answer it.
    fn heard(&self) {
        if let Some(waiting) = self.state().as_mut() {
            *waiting = Waiting::Heard;
        }
    }

    /// Whether a question waits that no page took.
    fn is_unheard(&self) -> bool {
        *self.state() == Some(Waiting::Unheard)
    }

    /// Ends the question that waits; answers whether there was one.
    fn settle(&self) -> bool {
        self.state().take().is_some()
    }
}

#[cfg(target_os = "macos")]
static SYSTEM_QUIT: SystemQuit = SystemQuit::new();

/// The page's word on a Quit it was sent: `asking` as soon as it has it, `stay` when Kition stays
/// open. When it may leave it quits (`window_action`).
#[tauri::command]
pub fn answer_quit(app: AppHandle, answer: String) -> Result<(), String> {
    match answer.as_str() {
        "asking" => {
            #[cfg(target_os = "macos")]
            SYSTEM_QUIT.heard();
        }
        "stay" => {
            answer_system(&app, false);
        }
        other => return Err(format!("unsupported answer to Quit: {other}")),
    }
    Ok(())
}

/// Tells the system whether Kition ends, when it waits for that; answers whether it did.
pub fn answer_system<R: Runtime>(app: &AppHandle<R>, ends: bool) -> bool {
    #[cfg(target_os = "macos")]
    if SYSTEM_QUIT.settle() {
        let _ = app.run_on_main_thread(move || {
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                objc2_app_kit::NSApplication::sharedApplication(mtm)
                    .replyToApplicationShouldTerminate(ends);
            }
        });
        return true;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, ends);
    false
}

#[cfg(target_os = "macos")]
pub use system::take_questions;

#[cfg(target_os = "macos")]
mod system {
    use std::sync::OnceLock;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
    use tauri::{AppHandle, Manager, Runtime};

    use super::SYSTEM_QUIT;
    use crate::desktop::MAIN_WINDOW;

    /// The longest Kition waits for its page to say that it asks. A page that does not run (it is
    /// still loading, or it hangs) must not keep the computer from shutting down.
    const HEARD_WITHIN: Duration = Duration::from_secs(3);

    type Answer = Box<dyn Fn() -> NSApplicationTerminateReply + Send + Sync>;
    static ANSWER: OnceLock<Answer> = OnceLock::new();

    extern "C-unwind" fn should_terminate(
        _: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
    ) -> NSApplicationTerminateReply {
        ANSWER
            .get()
            .map_or(NSApplicationTerminateReply::TerminateNow, |answer| answer())
    }

    /// Adds the system's question to the delegate class `class`; answers whether it took it.
    fn add_question(class: &AnyClass) -> bool {
        type Question =
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> NSApplicationTerminateReply;
        let question: Question = should_terminate;
        // SAFETY: the function has the arguments and the result the type encoding names (an object
        // and an unsigned integer as wide as a pointer), which is what AppKit calls it with.
        unsafe {
            let question = std::mem::transmute::<Question, Imp>(question);
            objc2::ffi::class_addMethod(
                std::ptr::from_ref(class).cast_mut(),
                sel!(applicationShouldTerminate:),
                question,
                c"Q@:@".as_ptr(),
            )
            .as_bool()
        }
    }

    /// Takes the system's questions from now on. Runs on the main thread, once the app launched.
    pub fn take_questions<R: Runtime>(app: &AppHandle<R>) {
        let handle = app.clone();
        let _ = ANSWER.set(Box::new(move || asked(&handle)));
        let taken = MainThreadMarker::new()
            .and_then(|mtm| NSApplication::sharedApplication(mtm).delegate())
            .is_some_and(|delegate| {
                let delegate: &AnyObject = delegate.as_ref();
                add_question(delegate.class())
            });
        if !taken {
            eprintln!("Quit from the Dock will not ask about documents that are not saved");
        }
    }

    fn asked<R: Runtime>(app: &AppHandle<R>) -> NSApplicationTerminateReply {
        if crate::CLEANED_UP.load(Ordering::SeqCst) {
            return NSApplicationTerminateReply::TerminateNow;
        }
        if !SYSTEM_QUIT.ask() {
            return NSApplicationTerminateReply::TerminateCancel;
        }
        if app.get_webview_window(MAIN_WINDOW).is_none() {
            // No page to ask: the runtime stops, then the system has its answer.
            app.exit(0);
        } else {
            crate::menu::emit_renderer_action(app, crate::menu::QUIT);
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(HEARD_WITHIN).await;
                if SYSTEM_QUIT.is_unheard() {
                    app.exit(0);
                }
            });
        }
        NSApplicationTerminateReply::TerminateLater
    }

    #[cfg(test)]
    mod tests {
        use objc2::runtime::{ClassBuilder, NSObject, NSObjectProtocol};
        use objc2::{ClassType, msg_send, rc::Retained};

        use super::*;

        /// A delegate class without the question, like the window library's.
        #[test]
        fn the_delegate_is_asked_before_the_app_ends() {
            let class = ClassBuilder::new(c"KitionQuitTestDelegate", NSObject::class())
                .map(ClassBuilder::register);
            let Some(class) = class else {
                panic!("the test's class is there already");
            };
            // SAFETY: a plain subclass of NSObject, made with alloc and init.
            let delegate: Retained<NSObject> = unsafe { msg_send![class, new] };
            assert!(!delegate.respondsToSelector(sel!(applicationShouldTerminate:)));
            assert!(add_question(class));
            assert!(delegate.respondsToSelector(sel!(applicationShouldTerminate:)));

            let _ = ANSWER.set(Box::new(|| NSApplicationTerminateReply::TerminateLater));
            let sender: *mut AnyObject = std::ptr::null_mut();
            // SAFETY: the method added above, with the arguments AppKit gives it.
            let reply: NSApplicationTerminateReply =
                unsafe { msg_send![&*delegate, applicationShouldTerminate: sender] };
            assert_eq!(reply, NSApplicationTerminateReply::TerminateLater);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SystemQuit;

    #[test]
    fn the_system_waits_for_one_answer() {
        let quit = SystemQuit::new();
        assert!(!quit.settle(), "nobody asked");
        assert!(quit.ask());
        assert!(!quit.ask(), "the same question again is not a new one");
        assert!(quit.is_unheard(), "no page took it yet");
        quit.heard();
        assert!(!quit.is_unheard());
        assert!(quit.settle());
        assert!(!quit.settle(), "answered once");
        assert!(quit.ask(), "the next Quit asks again");
        assert!(quit.is_unheard(), "and waits for the page again");
    }

    #[test]
    fn a_page_that_answers_a_menu_quit_answers_no_system() {
        let quit = SystemQuit::new();
        quit.heard();
        assert!(!quit.is_unheard());
        assert!(!quit.settle());
    }
}
