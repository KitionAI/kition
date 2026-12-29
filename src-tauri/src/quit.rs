//! Quitting: the menu's Quit, and on macOS also Quit in the Dock, logging out, restarting and
//! shutting down, where the system asks the application delegate and waits for the answer (the
//! window library's delegate does not take that question, so it is added to its class here). An
//! update and a restart for the proxy end every window as well, and ask the same way.
//!
//! Each is a round of questions to the pages of the windows (`src/services/desktopClient/tauriBridge.ts`),
//! one after the other from the front window on: a page lets no agent write any more, then asks the
//! person about documents that are not saved. A page that agreed stays held, so nothing in it changes
//! until Kition ends or the round is over; one that stays ends the round, and the others are free again.
//!
//! Questions are numbered: an answer or a time limit acts on its own question only. Asked to quit
//! again, Kition asks the window whose turn it is once more, also for the system, so a page that
//! stopped answering holds nothing up for ever. That a page says nothing is no permission to lose what
//! it holds: Kition stays, unless no page has run.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::{Notify, oneshot};

use crate::menu;
use crate::windows::{Here, Windows};

/// The longest a page has to say that it asks.
const HEARD_WITHIN: Duration = Duration::from_secs(3);

/// The question a window's page has to answer now.
struct Question {
    number: u64,
    window: String,
    /// The page has it, and will answer.
    heard: bool,
    /// The time to take it is over, and nothing but this page waits for its answer.
    late: bool,
    /// How many pages the window had since it was asked: a time limit is one page's.
    turn: u32,
}

/// Every window is asked, one after the other.
struct Round {
    question: Option<Question>,
    /// The windows whose pages are held, each with the number of the question it agreed to.
    agreed: Vec<(String, u64)>,
    /// What an update or a restart waits for; without it Kition quits once all agreed.
    done: Option<oneshot::Sender<bool>>,
    limit: Duration,
}

struct State {
    /// The number of the last question.
    last: u64,
    round: Option<Round>,
    /// macOS waits for an answer.
    system_waits: bool,
    /// The windows whose page runs, so it may hold documents that are not saved.
    pages: Vec<String>,
    /// Kition ends: what runs in it is being stopped.
    ends: bool,
}

pub struct Quit {
    state: Mutex<State>,
    /// A round ended.
    settled: Notify,
}

pub static QUIT: Quit = Quit::new();

/// What a question does to the app.
trait Shell: Clone + Send + 'static {
    /// The windows on the screen, by label, the front one first.
    fn windows(&self) -> Vec<String>;
    fn ask_page(&self, window: &str, question: u64);
    /// Kition stays: the page that agreed to `question` is in use again.
    fn free_page(&self, window: &str, question: u64);
    fn exit(&self);
    fn answer_system(&self, ends: bool);
}

impl<R: Runtime> Shell for AppHandle<R> {
    fn windows(&self) -> Vec<String> {
        let windows = self.state::<Windows>().on_screen();
        windows.iter().map(|window| window.label.clone()).collect()
    }

    fn ask_page(&self, window: &str, question: u64) {
        let _ = self.emit_to(
            window,
            menu::MENU_EVENT,
            serde_json::json!({ "action": menu::QUIT, "question": question }),
        );
    }

    fn free_page(&self, window: &str, question: u64) {
        let _ = self.emit_to(
            window,
            menu::MENU_EVENT,
            serde_json::json!({ "action": menu::QUIT_STAYS, "question": question }),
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

/// What comes next in a round.
enum Step {
    Ask(String, u64, Duration),
    /// Every window agreed: Kition quits, or what waits for them goes on.
    Go(Option<oneshot::Sender<bool>>),
}

impl State {
    /// Puts the next question to `window`, or to the one after those of `windows` that agreed.
    fn next(&mut self, windows: &[String], again: Option<String>) -> Option<Step> {
        let round = self.round.as_mut()?;
        let window = again.or_else(|| {
            let agreed = |window: &&String| round.agreed.iter().any(|(other, _)| other == *window);
            windows.iter().find(|window| !agreed(window)).cloned()
        });
        let Some(window) = window else {
            round.question = None;
            let done = round.done.take();
            // What waited for the windows begins at once: a Quit meanwhile joins it.
            self.ends |= done.is_some();
            return Some(Step::Go(done));
        };
        self.last += 1;
        round.question = Some(Question {
            number: self.last,
            window: window.clone(),
            heard: false,
            late: false,
            turn: 0,
        });
        Some(Step::Ask(window, self.last, round.limit))
    }

    /// The question of `window`, when it is the one that waits.
    fn question_of(&mut self, window: &str) -> Option<&mut Question> {
        let question = self.round.as_mut()?.question.as_mut();
        question.filter(|question| question.window == window)
    }

    /// Whether what a round would undo has to wait for its end. One whose only page does not answer
    /// holds nothing up.
    fn busy(&self) -> bool {
        self.ends
            || self.round.as_ref().is_some_and(|round| {
                round
                    .question
                    .as_ref()
                    .is_none_or(|question| !question.late)
            })
    }
}

impl Quit {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                last: 0,
                round: None,
                system_waits: false,
                pages: Vec::new(),
                ends: false,
            }),
            settled: Notify::const_new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the windows whether Kition may end; `system` when macOS asks. Answers whether macOS is to
    /// wait: it waits once, and the end of the round is the answer it gets.
    fn ask(&'static self, shell: &impl Shell, system: bool, limit: Duration) -> bool {
        let windows = shell.windows();
        let mut state = self.state();
        let waits = system && !state.system_waits;
        state.system_waits |= system;
        if state.ends {
            return waits;
        }
        let round = state.round.get_or_insert_with(|| Round {
            question: None,
            agreed: Vec::new(),
            done: None,
            limit,
        });
        round.limit = limit;
        let again = round
            .question
            .take()
            .map(|question| question.window)
            .filter(|window| windows.contains(window));
        let step = state.next(&windows, again);
        drop(state);
        self.take(shell, step);
        waits
    }

    /// Asks every window but `first`, whose page asked its person already and is held, whether all of
    /// them may go, for an update or a restart. Kition ends from then on when they may (`true`), until
    /// [`Quit::ended`] or [`Quit::stays`]. `false` also when Kition is quitting already.
    async fn all_may_go(&'static self, shell: &impl Shell, first: &str, limit: Duration) -> bool {
        let windows = shell.windows();
        let (done, answer) = oneshot::channel();
        let step = {
            let mut state = self.state();
            if state.busy() {
                return false;
            }
            state.round = Some(Round {
                question: None,
                agreed: vec![(first.to_owned(), 0)],
                done: Some(done),
                limit,
            });
            state.next(&windows, None)
        };
        self.take(shell, step);
        answer.await.unwrap_or(false)
    }

    fn take(&'static self, shell: &impl Shell, step: Option<Step>) {
        match step {
            None => {}
            Some(Step::Ask(window, number, limit)) => {
                shell.ask_page(&window, number);
                self.limit(shell, number, 0, limit);
            }
            Some(Step::Go(None)) => shell.exit(),
            Some(Step::Go(Some(done))) => {
                let _ = done.send(true);
            }
        }
    }

    /// The page has `limit` from now on to take question `number`.
    fn limit(&'static self, shell: &impl Shell, number: u64, turn: u32, limit: Duration) {
        let shell = shell.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(limit).await;
            self.unheard(&shell, number, turn);
        });
    }

    /// The time for the page to take question `number` is over.
    fn unheard(&'static self, shell: &impl Shell, number: u64, turn: u32) {
        let windows = shell.windows();
        let mut guard = self.state();
        let state = &mut *guard;
        let Some(round) = state.round.as_mut() else {
            return;
        };
        let others = !round.agreed.is_empty() || round.done.is_some();
        let Some(question) = round.question.as_mut().filter(|question| {
            question.number == number && question.turn == turn && !question.heard
        }) else {
            return;
        };
        if !state.pages.contains(&question.window) {
            // No page holds anything.
            let agreed = (question.window.clone(), number);
            round.agreed.push(agreed);
            let step = state.next(&windows, None);
            drop(guard);
            self.take(shell, step);
        } else if state.system_waits || others {
            self.over(shell, guard);
        } else {
            question.late = true;
            drop(guard);
            self.settled.notify_waiters();
        }
    }

    /// The word of the page of `window` on question `number`: `asking` when it has it, then `leave` or
    /// `stay`. Answers whether the question still waits for it.
    fn answer(
        &'static self,
        shell: &impl Shell,
        window: &str,
        number: u64,
        answer: &str,
    ) -> Result<bool, String> {
        let windows = shell.windows();
        let mut state = self.state();
        let Some(question) = state
            .question_of(window)
            .filter(|question| question.number == number)
        else {
            return Ok(false);
        };
        match answer {
            "asking" => {
                question.heard = true;
                question.late = false;
            }
            "leave" => {
                if let Some(round) = state.round.as_mut() {
                    round.agreed.push((window.to_owned(), number));
                }
                let step = state.next(&windows, None);
                drop(state);
                self.take(shell, step);
            }
            "stay" => {
                self.over(shell, state);
            }
            other => return Err(format!("unsupported answer to Quit: {other}")),
        }
        Ok(true)
    }

    /// The page of `window` runs from now on, before it opens a document. Answers the question that
    /// waits for it: the page before it did not answer, or it was asked while none ran.
    fn page_runs(&self, window: &str) -> Option<u64> {
        let mut state = self.state();
        if !state.pages.iter().any(|page| page == window) {
            state.pages.push(window.to_owned());
        }
        // Nobody asked this page: the one before it agreed, or there was none.
        if let Some(round) = state.round.as_mut() {
            round.agreed.retain(|(other, _)| other != window);
        }
        state.question_of(window).map(|question| question.number)
    }

    /// The page of `window` is gone, with all it held. The next one is asked again, and has as long.
    fn page_left(&'static self, shell: &impl Shell, window: &str) {
        let mut state = self.state();
        state.pages.retain(|page| page != window);
        if let Some(round) = state.round.as_mut() {
            round.agreed.retain(|(other, _)| other != window);
        }
        let limit = state.round.as_ref().map(|round| round.limit);
        let asked = state.question_of(window).map(|question| {
            question.heard = false;
            question.turn += 1;
            (question.number, question.turn)
        });
        drop(state);
        if let (Some((number, turn)), Some(limit)) = (asked, limit) {
            self.limit(shell, number, turn, limit);
        }
    }

    /// `window` is closed: nothing in it is lost by quitting.
    fn window_closed(&'static self, shell: &impl Shell, window: &str) {
        let windows = shell.windows();
        let mut state = self.state();
        state.pages.retain(|page| page != window);
        if let Some(round) = state.round.as_mut() {
            round.agreed.retain(|(other, _)| other != window);
        }
        let step = if state.question_of(window).is_some() {
            state.next(&windows, None)
        } else {
            None
        };
        drop(state);
        self.take(shell, step);
    }

    /// Kition ends from now on; `false` when it does already.
    pub fn begins(&self) -> bool {
        !std::mem::replace(&mut self.state().ends, true)
    }

    /// Waits until no round is under way: what a page that agreed would not survive, or what it does
    /// not know of, such as another workspace in its window, comes after it.
    pub async fn idle(&self) {
        loop {
            let settled = self.settled.notified();
            if !self.state().busy() {
                return;
            }
            settled.await;
        }
    }

    /// The window whose page is asked now, while a round is under way; empty once all agreed.
    pub fn under_way(&self) -> Option<String> {
        let state = self.state();
        let question = state
            .round
            .as_ref()
            .and_then(|round| round.question.as_ref());
        let window = question.map(|question| question.window.clone());
        state.busy().then(|| window.unwrap_or_default())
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
        if !ends {
            return self.over(shell, state);
        }
        state.ends = true;
        let waited = std::mem::take(&mut state.system_waits);
        drop(state);
        if waited {
            shell.answer_system(true);
        }
        waited
    }

    /// The round is over and Kition stays: the pages that agreed are free, and what waits hears it.
    /// Answers whether the system waited.
    fn over(&self, shell: &impl Shell, mut state: MutexGuard<'_, State>) -> bool {
        let round = state.round.take();
        let waited = std::mem::take(&mut state.system_waits);
        state.ends = false;
        drop(state);
        if waited {
            shell.answer_system(false);
        }
        if let Some(round) = round {
            for (window, question) in round.agreed {
                shell.free_page(&window, question);
            }
            if let Some(done) = round.done {
                let _ = done.send(false);
            }
        }
        self.settled.notify_waiters();
        waited
    }
}

/// The menu's Quit.
pub fn ask(app: &AppHandle) {
    QUIT.ask(app, false, HEARD_WITHIN);
}

/// Whether every window may go, for an update or a restart that the page of `first` asked for
/// ([`Quit::all_may_go`]).
pub async fn all_may_go(app: &AppHandle, first: &str) -> bool {
    QUIT.all_may_go(app, first, HEARD_WITHIN).await
}

/// The window `label` loads its page anew.
pub fn page_left<R: Runtime>(app: &AppHandle<R>, label: &str) {
    QUIT.page_left(app, label);
}

/// The window `label` is closed.
pub fn window_closed<R: Runtime>(app: &AppHandle<R>, label: &str) {
    QUIT.window_closed(app, label);
}

/// The page's word on a Quit it was sent; whether that Quit still waits for it.
#[tauri::command]
pub fn answer_quit(
    app: AppHandle,
    here: Here,
    question: u64,
    answer: String,
) -> Result<bool, String> {
    QUIT.answer(&app, &here.label, question, &answer)
}

/// The page takes Quits from now on; the one that waits for it already.
#[tauri::command]
pub fn quit_page_runs(here: Here) -> Option<u64> {
    QUIT.page_runs(&here.label)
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
        use crate::desktop::MAIN_WINDOW;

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
            assert_eq!(QUIT.page_runs(MAIN_WINDOW), None);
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
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, Sender, channel};

    use super::*;
    use crate::desktop::MAIN_WINDOW;

    const LONG: Duration = Duration::from_secs(3600);
    const NOTES: &str = "workspace-1";
    const WORK: &str = "workspace-2";

    #[derive(Debug, PartialEq, Eq)]
    pub enum Did {
        /// The first window was asked this question.
        Asked(u64),
        /// Another window was asked it.
        AskedIn(&'static str, u64),
        /// The window that agreed to this question is in use again.
        Freed(&'static str, u64),
        Exit,
        Answered(bool),
    }

    /// The app of a test: it says what was done to it.
    #[derive(Clone)]
    pub struct Stub {
        windows: Arc<Mutex<Vec<&'static str>>>,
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
            Self::with(if window { &[MAIN_WINDOW] } else { &[] })
        }

        pub fn with_window() -> (Self, Seen) {
            Self::new(true)
        }

        /// Kition with `windows` on the screen, the front one first.
        fn with(windows: &[&'static str]) -> (Self, Seen) {
            let (did, seen) = channel();
            let windows = Arc::new(Mutex::new(windows.to_vec()));
            (Self { windows, did }, Seen(seen))
        }

        fn close(&self, window: &str) {
            self.open().retain(|open| *open != window);
        }

        fn open(&self) -> MutexGuard<'_, Vec<&'static str>> {
            self.windows.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn named(&self, window: &str) -> &'static str {
            let known = [MAIN_WINDOW, NOTES, WORK];
            known.into_iter().find(|name| *name == window).unwrap_or("")
        }
    }

    impl Shell for Stub {
        fn windows(&self) -> Vec<String> {
            self.open().iter().map(|&window| window.into()).collect()
        }

        fn ask_page(&self, window: &str, question: u64) {
            let _ = self.did.send(match self.named(window) {
                MAIN_WINDOW => Did::Asked(question),
                other => Did::AskedIn(other, question),
            });
        }

        fn free_page(&self, window: &str, question: u64) {
            let _ = self.did.send(Did::Freed(self.named(window), question));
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
        QUIT.page_runs(MAIN_WINDOW);
        assert!(QUIT.ask(&shell, true, Duration::ZERO));
        assert_eq!(did.next(), Did::Asked(1));
        assert_eq!(did.next(), Did::Answered(false));
        assert_eq!(
            QUIT.answer(&shell, MAIN_WINDOW, 1, "asking"),
            Ok(false),
            "too late"
        );
        assert_eq!(
            QUIT.answer(&shell, MAIN_WINDOW, 1, "leave"),
            Ok(false),
            "too late"
        );
        assert!(did.nothing());
    }

    #[test]
    fn a_window_whose_page_never_ran_keeps_nothing_open() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs(MAIN_WINDOW);
        QUIT.page_left(&shell, MAIN_WINDOW);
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
        QUIT.page_runs(MAIN_WINDOW);
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "asking"), Ok(true));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "stay"), Ok(true));
        assert!(QUIT.ask(&shell, true, LONG), "the next Quit is a new one");
        QUIT.unheard(&shell, 1, 0);
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "leave"), Ok(false));
        assert_eq!(did.next(), Did::Asked(1));
        assert_eq!(did.next(), Did::Answered(false));
        assert_eq!(did.next(), Did::Asked(2));
        assert!(did.nothing());
        assert!(QUIT.answer(&shell, MAIN_WINDOW, 2, "perhaps").is_err());
    }

    #[test]
    fn a_quit_from_the_menu_joins_the_one_the_system_waits_for() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs(MAIN_WINDOW);
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "asking"), Ok(true));
        assert!(!QUIT.ask(&shell, false, LONG));
        assert_eq!((did.next(), did.next()), (Did::Asked(1), Did::Asked(2)));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "stay"), Ok(false));
        assert!(did.nothing(), "the system waits on");
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 2, "leave"), Ok(true));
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
        QUIT.page_runs(MAIN_WINDOW);
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "asking"), Ok(true));
        QUIT.unheard(&shell, 1, 0);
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
        QUIT.page_runs(MAIN_WINDOW);
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "asking"), Ok(true));
        QUIT.page_left(&shell, MAIN_WINDOW);
        assert_eq!(QUIT.page_runs(MAIN_WINDOW), Some(1));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "leave"), Ok(true));
        assert_eq!((did.next(), did.next()), (Did::Asked(1), Did::Exit));
    }

    #[test]
    fn a_kition_that_stays_after_all_tells_the_system_and_can_be_quit_again() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with_window();
        QUIT.page_runs(MAIN_WINDOW);
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 1, "leave"), Ok(true));
        assert!(QUIT.begins());
        assert!(QUIT.settle(&shell, false));
        assert_eq!(
            [did.next(), did.next(), did.next()],
            [Did::Asked(1), Did::Exit, Did::Answered(false)]
        );
        assert!(QUIT.ask(&shell, true, LONG));
        assert!(QUIT.begins());
    }

    /// Runs the pages of `windows`.
    fn pages(quit: &'static Quit, windows: &[&str]) {
        for window in windows {
            assert_eq!(quit.page_runs(window), None);
        }
    }

    #[test]
    fn every_window_is_asked_before_kition_ends() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, MAIN_WINDOW, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        assert!(!QUIT.ask(&shell, false, LONG));
        assert_eq!(did.next(), Did::AskedIn(NOTES, 1), "the front one first");
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "asking"), Ok(true));
        assert!(did.nothing(), "one after the other");
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "leave"), Ok(true));
        assert_eq!(did.next(), Did::Asked(2));
        assert_eq!(QUIT.answer(&shell, WORK, 2, "leave"), Ok(false), "not its");
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 2, "leave"), Ok(true));
        assert_eq!(did.next(), Did::AskedIn(WORK, 3));
        assert!(did.nothing(), "Kition ends once all agreed");
        assert_eq!(QUIT.answer(&shell, WORK, 3, "leave"), Ok(true));
        assert_eq!(did.next(), Did::Exit);
    }

    #[test]
    fn one_window_that_stays_frees_the_ones_that_agreed() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, MAIN_WINDOW, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        assert!(QUIT.ask(&shell, true, LONG));
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "leave"), Ok(true));
        assert_eq!(QUIT.answer(&shell, MAIN_WINDOW, 2, "leave"), Ok(true));
        assert_eq!(QUIT.answer(&shell, WORK, 3, "stay"), Ok(true));
        assert_eq!(did.next(), Did::AskedIn(NOTES, 1));
        assert_eq!(did.next(), Did::Asked(2));
        assert_eq!(did.next(), Did::AskedIn(WORK, 3));
        assert_eq!(did.next(), Did::Answered(false));
        assert_eq!(did.next(), Did::Freed(NOTES, 1));
        assert_eq!(did.next(), Did::Freed(MAIN_WINDOW, 2));
        assert!(did.nothing());
        // The next Quit asks all of them again.
        assert!(!QUIT.ask(&shell, false, LONG));
        assert_eq!(did.next(), Did::AskedIn(NOTES, 4));
    }

    #[test]
    fn a_second_quit_asks_the_window_again_and_finds_a_dead_page() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        assert!(!QUIT.ask(&shell, false, LONG));
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "leave"), Ok(true));
        assert_eq!(QUIT.answer(&shell, WORK, 2, "asking"), Ok(true));
        assert_eq!(
            (did.next(), did.next()),
            (Did::AskedIn(NOTES, 1), Did::AskedIn(WORK, 2))
        );
        // The page of `work` stopped with the question open. The system asks: it waits no longer
        // than a page has to answer, and the window that agreed is free.
        assert!(QUIT.ask(&shell, true, Duration::ZERO));
        assert_eq!(did.next(), Did::AskedIn(WORK, 3), "whose turn it was");
        assert_eq!(did.next(), Did::Answered(false));
        assert_eq!(did.next(), Did::Freed(NOTES, 1));
        assert_eq!(QUIT.answer(&shell, WORK, 2, "leave"), Ok(false), "too late");
        assert!(did.nothing());
    }

    #[test]
    fn a_page_asked_again_is_still_freed() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        QUIT.ask(&shell, false, LONG);
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "asking"), Ok(true));
        QUIT.ask(&shell, false, LONG);
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "leave"), Ok(false));
        assert_eq!(QUIT.answer(&shell, NOTES, 2, "leave"), Ok(true));
        assert_eq!(QUIT.answer(&shell, WORK, 3, "stay"), Ok(true));
        assert_eq!(did.next(), Did::AskedIn(NOTES, 1));
        assert_eq!(did.next(), Did::AskedIn(NOTES, 2));
        assert_eq!(did.next(), Did::AskedIn(WORK, 3));
        assert_eq!(
            did.next(),
            Did::Freed(NOTES, 2),
            "by the question it agreed to"
        );
    }

    #[test]
    fn a_window_closed_meanwhile_counts_as_agreed() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, MAIN_WINDOW, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        QUIT.ask(&shell, true, LONG);
        assert_eq!(did.next(), Did::AskedIn(NOTES, 1));
        // One that waits for its turn closes, then the one that is asked.
        for window in [MAIN_WINDOW, NOTES] {
            shell.close(window);
            QUIT.window_closed(&shell, window);
        }
        assert_eq!(did.next(), Did::AskedIn(WORK, 2));
        shell.close(WORK);
        QUIT.window_closed(&shell, WORK);
        assert_eq!(did.next(), Did::Exit);
        assert!(did.nothing(), "the system hears it once all has stopped");
    }

    #[test]
    fn a_page_loaded_again_is_asked_again_within_the_limit() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        QUIT.ask(&shell, false, LONG);
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "leave"), Ok(true));
        assert_eq!(
            (did.next(), did.next()),
            (Did::AskedIn(NOTES, 1), Did::AskedIn(WORK, 2))
        );
        // What the page before it agreed to is not this page's word.
        QUIT.page_left(&shell, NOTES);
        assert_eq!(QUIT.page_runs(NOTES), None, "it is not its turn");
        assert_eq!(QUIT.answer(&shell, WORK, 2, "leave"), Ok(true));
        assert_eq!(did.next(), Did::AskedIn(NOTES, 3));
        // A time limit of the page before does not end the time of the next one, whose own does.
        QUIT.page_left(&shell, NOTES);
        QUIT.unheard(&shell, 3, 0);
        assert!(did.nothing());
        QUIT.unheard(&shell, 3, 1);
        assert_eq!(did.next(), Did::Exit, "no page of it runs");
    }

    #[test]
    fn a_silent_page_that_ran_keeps_kition_open() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, WORK];
        let (shell, did) = Stub::with(&windows);
        // `notes` never had a page; the page of `work` ran and says nothing.
        pages(&QUIT, &[WORK]);
        QUIT.ask(&shell, false, Duration::ZERO);
        assert_eq!(did.next(), Did::AskedIn(NOTES, 1));
        assert_eq!(did.next(), Did::AskedIn(WORK, 2));
        assert_eq!(did.next(), Did::Freed(NOTES, 1));
        assert_eq!(QUIT.answer(&shell, WORK, 2, "leave"), Ok(false));
        assert!(did.nothing());
    }

    #[test]
    fn an_answer_of_an_earlier_round_changes_nothing() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        QUIT.ask(&shell, false, LONG);
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "stay"), Ok(true));
        QUIT.ask(&shell, false, LONG);
        for answer in ["asking", "leave", "stay"] {
            assert_eq!(QUIT.answer(&shell, NOTES, 1, answer), Ok(false), "{answer}");
        }
        QUIT.unheard(&shell, 1, 0);
        assert_eq!(
            (did.next(), did.next()),
            (Did::AskedIn(NOTES, 1), Did::AskedIn(NOTES, 2))
        );
        assert!(did.nothing());
    }

    #[test]
    fn the_system_gets_one_answer_when_it_joins_a_round() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        assert!(!QUIT.ask(&shell, false, LONG));
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "leave"), Ok(true));
        assert!(QUIT.ask(&shell, true, LONG), "it waits for this round");
        assert_eq!(QUIT.answer(&shell, WORK, 3, "leave"), Ok(true));
        assert!(QUIT.begins());
        assert!(QUIT.settle(&shell, true));
        assert!(!QUIT.settle(&shell, true));
        let seen: Vec<_> = std::iter::from_fn(|| did.0.try_recv().ok()).collect();
        assert_eq!(
            seen,
            [
                Did::AskedIn(NOTES, 1),
                Did::AskedIn(WORK, 2),
                Did::AskedIn(WORK, 3),
                Did::Exit,
                Did::Answered(true),
            ]
        );
    }

    #[test]
    fn an_update_asks_the_other_windows_first() {
        static QUIT: Quit = Quit::new();
        let windows = [NOTES, WORK];
        let (shell, did) = Stub::with(&windows);
        pages(&QUIT, &windows);
        let ask = |answer: &'static str, question: u64| {
            let asked = shell.clone();
            let may =
                tauri::async_runtime::spawn(
                    async move { QUIT.all_may_go(&asked, NOTES, LONG).await },
                );
            assert_eq!(
                did.next(),
                Did::AskedIn(WORK, question),
                "not the one that asks"
            );
            assert_eq!(QUIT.answer(&shell, WORK, question, answer), Ok(true));
            tauri::async_runtime::block_on(may).unwrap_or_else(|error| panic!("{error}"))
        };
        assert!(!ask("stay", 1));
        assert_eq!(did.next(), Did::Freed(NOTES, 0));
        assert!(ask("leave", 2));
        assert!(did.nothing(), "the update ends Kition itself");
        // A Quit meanwhile joins it; when the update fails, all are free and the system hears it.
        assert!(QUIT.ask(&shell, true, LONG));
        assert!(did.nothing());
        assert!(QUIT.settle(&shell, false));
        assert_eq!(did.next(), Did::Answered(false));
        assert_eq!(did.next(), Did::Freed(NOTES, 0));
        assert_eq!(did.next(), Did::Freed(WORK, 2));
    }

    #[test]
    fn what_a_round_would_undo_waits_for_its_end() {
        static QUIT: Quit = Quit::new();
        let (shell, did) = Stub::with(&[NOTES]);
        pages(&QUIT, &[NOTES]);
        tauri::async_runtime::block_on(QUIT.idle());
        QUIT.ask(&shell, false, LONG);
        assert_eq!(did.next(), Did::AskedIn(NOTES, 1));
        assert_eq!(QUIT.under_way().as_deref(), Some(NOTES));
        let waits = tauri::async_runtime::spawn(QUIT.idle());
        std::thread::sleep(Duration::from_millis(50));
        assert!(!waits.inner().is_finished());
        assert_eq!(QUIT.answer(&shell, NOTES, 1, "stay"), Ok(true));
        assert!(tauri::async_runtime::block_on(waits).is_ok());
        assert_eq!(QUIT.under_way(), None);
        // A page that does not answer holds nothing else up, and may still answer.
        QUIT.ask(&shell, false, Duration::ZERO);
        tauri::async_runtime::block_on(QUIT.idle());
        assert_eq!(QUIT.answer(&shell, NOTES, 2, "leave"), Ok(true));
        assert_eq!(
            (did.next(), did.next()),
            (Did::AskedIn(NOTES, 2), Did::Exit)
        );
    }
}
