//! Quitting: the menu's Quit, and on macOS also Quit in the Dock, logging out, restarting and
//! shutting down, where the system asks the application delegate and waits for the answer (the
//! window library's delegate does not take that question, so it is added to its class here).
//!
//! Each is a question to the window's page (`src/services/desktopClient/tauriBridge.ts`), which
//! asks the person about documents that are not saved. Questions are numbered: an answer or a time
//! limit acts on its own question only. A new question takes the place of the one before, also as
//! what the system waits for, so a page that stopped answering holds nothing up for ever. That a
//! page says nothing is no permission to lose what it holds: Kition stays, unless no page has run.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::desktop::MAIN_WINDOW;
use crate::menu;

/// The longest the system waits for a page to say that it asks.
const HEARD_WITHIN: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Question {
    number: u64,
    /// The page has it, and will answer.
    heard: bool,
}

struct State {
    /// The number of the last question.
    last: u64,
    open: Option<Question>,
    /// macOS waits for an answer.
    system_waits: bool,
    /// The window's page runs, so it may hold documents that are not saved.
    page: bool,
    /// Kition ends: what runs in it is being stopped.
    ends: bool,
}

pub struct Quit(Mutex<State>);

pub static QUIT: Quit = Quit::new();

/// What a question does to the app.
trait Shell: Clone + Send + 'static {
    fn has_window(&self) -> bool;
    fn ask_page(&self, question: u64);
    fn exit(&self);
    fn answer_system(&self, ends: bool);
}

impl<R: Runtime> Shell for AppHandle<R> {
    fn has_window(&self) -> bool {
        self.get_webview_window(MAIN_WINDOW).is_some()
    }

    fn ask_page(&self, question: u64) {
        let _ = self.emit(
            menu::MENU_EVENT,
            serde_json::json!({ "action": menu::QUIT, "question": question }),
        );
    }

    fn exit(&self) {
        AppHandle::exit(self, 0);
    }

    fn answer_system(&self, ends: bool) {
        #[cfg(target_os = "macos")]
        let _ = self.run_on_main_thread(move || {
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                objc2_app_kit::NSApplication::sharedApplication(mtm)
                    .replyToApplicationShouldTerminate(ends);
            }
        });
        #[cfg(not(target_os = "macos"))]
        let _ = ends;
    }
}

impl Quit {
    const fn new() -> Self {
        Self(Mutex::new(State {
            last: 0,
            open: None,
            system_waits: false,
            page: false,
            ends: false,
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the page whether Kition may end; `system` when macOS asks. Answers whether macOS is to
    /// wait: it waits once, and the answer to the last question is the one it gets.
    fn ask(&'static self, shell: &impl Shell, system: bool, limit: Duration) -> bool {
        let has_window = shell.has_window();
        let mut state = self.state();
        let waits = system && !state.system_waits;
        state.system_waits |= system;
        if state.ends {
            return waits;
        }
        if !has_window {
            // No page holds anything.
            drop(state);
            shell.exit();
            return waits;
        }
        state.last += 1;
        let number = state.last;
        state.open = Some(Question {
            number,
            heard: false,
        });
        drop(state);
        shell.ask_page(number);
        let shell = shell.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(limit).await;
            self.unheard(&shell, number);
        });
        waits
    }

    /// The time for the page to take question `number` is over.
    fn unheard(&self, shell: &impl Shell, number: u64) {
        let mut state = self.state();
        let unheard = Question {
            number,
            heard: false,
        };
        if state.open != Some(unheard) {
            return;
        }
        if !state.page {
            state.open = None;
            drop(state);
            shell.exit();
        } else if state.system_waits {
            state.open = None;
            state.system_waits = false;
            drop(state);
            shell.answer_system(false);
        }
    }

    /// The page's word on question `number`: `asking` when it has it, then `leave` or `stay`.
    /// Answers whether the question still waits for it.
    fn answer(&self, shell: &impl Shell, number: u64, answer: &str) -> Result<bool, String> {
        let mut state = self.state();
        if state.open.is_none_or(|open| open.number != number) {
            return Ok(false);
        }
        match answer {
            "asking" => {
                state.open = Some(Question {
                    number,
                    heard: true,
                });
            }
            "leave" => {
                state.open = None;
                drop(state);
                shell.exit();
            }
            "stay" => {
                state.open = None;
                let waited = std::mem::take(&mut state.system_waits);
                drop(state);
                if waited {
                    shell.answer_system(false);
                }
            }
            other => return Err(format!("unsupported answer to Quit: {other}")),
        }
        Ok(true)
    }

    /// A page runs from now on, before it opens a document. Answers the question that waits: the
    /// page before it did not answer, or it was asked while none ran.
    fn page_runs(&self) -> Option<u64> {
        let mut state = self.state();
        state.page = true;
        state.open.map(|open| open.number)
    }

    /// The page is gone, with all it held.
    pub fn page_left(&self) {
        let mut state = self.state();
        state.page = false;
        if let Some(open) = state.open.as_mut() {
            open.heard = false;
        }
    }

    /// Kition ends from now on; `false` when it does already.
    pub fn begins(&self) -> bool {
        !std::mem::replace(&mut self.state().ends, true)
    }

    /// Everything has stopped: tells the system that Kition ends, when it waits for that; answers
    /// whether it did.
    pub fn ended<R: Runtime>(&self, app: &AppHandle<R>) -> bool {
        self.settle(app, true)
    }

    /// Kition stays open after all.
    pub fn stays<R: Runtime>(&self, app: &AppHandle<R>) {
        self.settle(app, false);
    }

    fn settle(&self, shell: &impl Shell, ends: bool) -> bool {
        let mut state = self.state();
        state.open = None;
        state.ends = ends;
        let waited = std::mem::take(&mut state.system_waits);
        drop(state);
        if waited {
            shell.answer_system(ends);
        }
        waited
    }
}

/// The menu's Quit.
pub fn ask(app: &AppHandle) {
    QUIT.ask(app, false, HEARD_WITHIN);
}

/// The page's word on a Quit it was sent; whether that Quit still waits for it.
#[tauri::command]
pub fn answer_quit(app: AppHandle, question: u64, answer: String) -> Result<bool, String> {
    QUIT.answer(&app, question, &answer)
}

/// The page takes Quits from now on; the one that waits for it already.
#[tauri::command]
pub fn quit_page_runs() -> Option<u64> {
    QUIT.page_runs()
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
    use tauri::{AppHandle, Runtime};

    use super::{HEARD_WITHIN, QUIT, Quit, Shell};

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
        let _ = ANSWER.set(Box::new(move || {
            if crate::CLEANED_UP.load(Ordering::SeqCst) {
                return NSApplicationTerminateReply::TerminateNow;
            }
            asked(&QUIT, &handle, HEARD_WITHIN)
        }));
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

    /// The system asks. While it waits for an answer already it is told Cancel, for this time.
    fn asked(
        quit: &'static Quit,
        shell: &impl Shell,
        limit: Duration,
    ) -> NSApplicationTerminateReply {
        if quit.ask(shell, true, limit) {
            NSApplicationTerminateReply::TerminateLater
        } else {
            NSApplicationTerminateReply::TerminateCancel
        }
    }

    #[cfg(test)]
    mod tests {
        use objc2::runtime::{ClassBuilder, NSObject, NSObjectProtocol};
        use objc2::{ClassType, msg_send, rc::Retained};

        use super::super::tests::{Did, Stub};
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

        #[test]
        fn the_system_waits_for_the_page_and_is_told_to_stay_when_it_says_nothing() {
            static QUIT: Quit = Quit::new();
            let (shell, did) = Stub::with_window();
            assert_eq!(QUIT.page_runs(), None);
            let reply = asked(&QUIT, &shell, Duration::ZERO);
            assert_eq!(reply, NSApplicationTerminateReply::TerminateLater);
            assert_eq!(did.next(), Did::Asked(1));
            assert_eq!(did.next(), Did::Answered(false));

            let reply = asked(&QUIT, &shell, Duration::from_secs(3600));
            assert_eq!(reply, NSApplicationTerminateReply::TerminateLater);
            let again = asked(&QUIT, &shell, Duration::from_secs(3600));
            assert_eq!(again, NSApplicationTerminateReply::TerminateCancel);
            assert_eq!((did.next(), did.next()), (Did::Asked(2), Did::Asked(3)));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};

    use super::*;

    const LONG: Duration = Duration::from_secs(3600);

    #[derive(Debug, PartialEq, Eq)]
    pub enum Did {
        Asked(u64),
        Exit,
        Answered(bool),
    }

    /// The app of a test: it says what was done to it.
    #[derive(Clone)]
    pub struct Stub {
        window: bool,
        did: Sender<Did>,
    }

    pub struct Seen(Receiver<Did>);

    impl Seen {
        pub fn next(&self) -> Did {
            self.0
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("nothing was done"))
        }

        fn nothing(&self) -> bool {
            self.0.try_recv().is_err()
        }
    }

    impl Stub {
        fn new(window: bool) -> (Self, Seen) {
            let (did, seen) = channel();
            (Self { window, did }, Seen(seen))
        }

        pub fn with_window() -> (Self, Seen) {
            Self::new(true)
        }
    }

    impl Shell for Stub {
        fn has_window(&self) -> bool {
            self.window
        }

        fn ask_page(&self, question: u64) {
            let _ = self.did.send(Did::Asked(question));
        }

        fn exit(&self) {
            let _ = self.did.send(Did::Exit);
        }

        fn answer_system(&self, ends: bool) {
            let _ = self.did.send(Did::Answered(ends));
        }
    }

    #[test]
    fn a_page_that_says_nothing_is_no_permission_to_end() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs();
        assert!(QUIT.ask(&shell, true, Duration::ZERO));
        assert_eq!(did.next(), Did::Asked(1));
        assert_eq!(did.next(), Did::Answered(false));
        assert_eq!(QUIT.answer(&shell, 1, "asking"), Ok(false), "too late");
        assert_eq!(QUIT.answer(&shell, 1, "leave"), Ok(false), "too late");
        assert!(did.nothing());
    }

    #[test]
    fn a_window_whose_page_never_ran_keeps_nothing_open() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs();
        QUIT.page_left();
        assert!(!QUIT.ask(&shell, false, Duration::ZERO));
        assert_eq!((did.next(), did.next()), (Did::Asked(1), Did::Exit));

        static CLOSED: Quit = Quit::new();
        let (shell, did) = Stub::new(false);
        assert!(CLOSED.ask(&shell, true, LONG), "it ends once all stopped");
        assert_eq!(did.next(), Did::Exit);
    }

    #[test]
    fn a_time_limit_and_an_answer_act_on_their_own_question() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs();
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, 1, "asking"), Ok(true));
        assert_eq!(QUIT.answer(&shell, 1, "stay"), Ok(true));
        assert!(QUIT.ask(&shell, true, LONG), "the next Quit is a new one");
        QUIT.unheard(&shell, 1);
        assert_eq!(QUIT.answer(&shell, 1, "leave"), Ok(false));
        assert_eq!(did.next(), Did::Asked(1));
        assert_eq!(did.next(), Did::Answered(false));
        assert_eq!(did.next(), Did::Asked(2));
        assert!(did.nothing());
        assert!(QUIT.answer(&shell, 2, "perhaps").is_err());
    }

    #[test]
    fn a_quit_from_the_menu_joins_the_one_the_system_waits_for() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs();
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, 1, "asking"), Ok(true));
        assert!(!QUIT.ask(&shell, false, LONG));
        assert_eq!((did.next(), did.next()), (Did::Asked(1), Did::Asked(2)));
        assert_eq!(QUIT.answer(&shell, 1, "stay"), Ok(false));
        assert!(did.nothing(), "the system waits on");
        assert_eq!(QUIT.answer(&shell, 2, "leave"), Ok(true));
        assert_eq!(did.next(), Did::Exit);
        assert!(QUIT.begins());
        assert!(!QUIT.begins(), "it ends once");
        assert!(!QUIT.ask(&shell, true, LONG), "it waits already");
        assert!(QUIT.settle(&shell, true));
        assert_eq!(did.next(), Did::Answered(true));
    }

    #[test]
    fn a_page_that_stopped_after_it_took_the_question_holds_the_system_up_no_longer_than_the_next()
    {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs();
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, 1, "asking"), Ok(true));
        QUIT.unheard(&shell, 1);
        assert_eq!(did.next(), Did::Asked(1));
        assert!(did.nothing(), "the person may take their time");

        assert!(!QUIT.ask(&shell, true, Duration::ZERO));
        assert_eq!(did.next(), Did::Asked(2));
        assert_eq!(did.next(), Did::Answered(false));
        assert!(QUIT.ask(&shell, true, LONG), "the system may ask again");
    }

    #[test]
    fn a_page_that_reloads_with_the_question_open_is_asked_it_again() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs();
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, 1, "asking"), Ok(true));
        QUIT.page_left();
        assert_eq!(QUIT.page_runs(), Some(1));
        assert_eq!(QUIT.answer(&shell, 1, "leave"), Ok(true));
        assert_eq!((did.next(), did.next()), (Did::Asked(1), Did::Exit));
    }

    #[test]
    fn a_kition_that_stays_after_all_tells_the_system_and_can_be_quit_again() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs();
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, 1, "leave"), Ok(true));
        assert!(QUIT.begins());
        assert!(QUIT.settle(&shell, false));
        assert_eq!(
            [did.next(), did.next(), did.next()],
            [Did::Asked(1), Did::Exit, Did::Answered(false)]
        );
        assert!(QUIT.ask(&shell, true, LONG));
        assert!(QUIT.begins());
    }
}
