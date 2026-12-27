// Copied from kition-sdk crates/kition-kit/src/session/saved.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Whether a document has unsaved changes (engine contract E4), kept in one place for every kit whose
//! document is a KDM state.

use std::cell::{Cell, RefCell};

use kition_kdm::KdmState;

/// What the file of a document holds, and whether the document is that: [`crate::KitDocument::dirty`] is
/// [`SavedState::unsaved`].
///
/// Each change of the document is told by what made it, and [`SavedState::stepped`] alone compares the
/// document with its file: an undo, a redo, a step taken back and the answer to a live submission may come
/// back to what the file holds. Then nothing is unsaved, so a failed agent call that is taken back leaves
/// the agent's earlier steps to undo (KHP A53).
///
/// The state it keeps shares the document's objects, but for those changed since.
#[derive(Default)]
pub struct SavedState {
    /// The state the file holds; `None` when no state the document can come back to is that.
    file: Option<KdmState>,
    /// The state whose bytes `save` gave, until the host says whether they reached the file. It says neither when
    /// the document changed while they were written (E4): the file may then hold this state or `file`.
    given: RefCell<Option<KdmState>>,
    /// The state whose bytes `save` gave before the document took something in ([`SavedState::took_in`]), until the
    /// host says whether they reached the file: they are then what it holds, and not the document.
    given_before: RefCell<Option<KdmState>>,
    /// Bytes of another state than `file` were given before those of [`SavedState::given`] and the host said nothing
    /// of them: the file may hold them, whatever becomes of the later ones, until a save is marked.
    superseded: Cell<bool>,
    /// The same of bytes of `file` itself: they say nothing while the file is that, and may yet be written over
    /// another one read in its place.
    repeated: Cell<bool>,
    /// The document is `file`: so [`SavedState::stepped`] found it, and nothing changed it since.
    is_file: bool,
    unsaved: bool,
}

impl SavedState {
    /// A document opened from its file, or read again whole: `state` is what the file holds.
    pub fn opened(state: &KdmState) -> Self {
        Self { file: copy(state), is_file: true, ..Self::default() }
    }

    /// A document its file does not hold: a new one, a draft, a recovered one.
    pub fn new_document() -> Self {
        Self { unsaved: true, ..Self::default() }
    }

    /// Whether the document has changes its file does not.
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }

    /// The document changed: an edit, or another person's.
    pub fn changed(&mut self) {
        self.is_file = false;
        self.unsaved = true;
    }

    /// An undo, a redo or a step taken back made the document `state`, or a live submission was answered.
    pub fn stepped(&mut self, state: &KdmState) {
        self.is_file = self.is_the_file(state);
        self.unsaved = !(self.is_file && self.known());
    }

    /// Whether the file holds `file`, whatever becomes of the bytes the host said nothing of: they are those of
    /// `file` itself, or there are none.
    fn known(&self) -> bool {
        let same = |given: &RefCell<Option<KdmState>>| given.borrow().as_ref().is_none_or(|given| self.is_the_file(given));
        !self.superseded.get() && same(&self.given) && same(&self.given_before)
    }

    fn is_the_file(&self, state: &KdmState) -> bool {
        self.file.as_ref().is_some_and(|file| state.same_content(file))
    }

    /// [`crate::KitDocument::save`] gave the bytes of `state` for the file.
    pub fn gave(&self, state: &KdmState) {
        if let Some(earlier) = self.given.replace(copy(state)).or_else(|| self.given_before.take()) {
            let kind = if self.is_the_file(&earlier) { &self.repeated } else { &self.superseded };
            kind.set(true);
        }
    }

    /// [`crate::KitDocument::mark_saved`]: the bytes given last are in the file. The document, `state` now, may
    /// have changed since.
    pub fn saved(&mut self, state: &KdmState) {
        match self.given.take().or_else(|| self.given_before.take()) {
            Some(given) => {
                self.file = Some(given);
                self.superseded.set(false);
                self.repeated.set(false);
                self.stepped(state);
            }
            None => *self = Self::opened(state),
        }
    }

    /// [`crate::KitDocument::save_dropped`]: the bytes given last did not reach the file, which holds what it
    /// held before them. A document undone to that while they were written is saved now.
    pub fn dropped(&mut self) {
        if self.given.take().is_none() {
            self.given_before.take();
        }
        if self.is_file && !self.superseded.get() {
            self.unsaved = false;
        }
    }

    /// The document took in what its file, the stored KDM state or its stored comments hold beside it, and is
    /// `state` now. `same`: it is nothing but what they hold. Otherwise the document has changes of its own on
    /// top, and no undo comes back to what the file holds: that would take back what was taken in.
    ///
    /// The answer to a save under way is still about the bytes it gave, not about the document that took this in: until
    /// it comes, they may yet be written over what the file holds.
    pub fn took_in(&mut self, state: &KdmState, same: bool) {
        let given = self.given.take().or_else(|| self.given_before.take());
        let repeated = self.repeated.take();
        let another = !self.is_the_file(state);
        let superseded = self.superseded.take() || (repeated && another);
        *self = if same { Self::opened(state) } else { Self::new_document() };
        self.given_before.replace(given);
        self.superseded.set(superseded);
        self.repeated.set(repeated && !another);
        if same {
            self.unsaved = !self.known();
        }
    }
}

fn copy(state: &KdmState) -> Option<KdmState> {
    state.fork(state.actor()).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::Arc;

    use kition_kdm::{ActorId, DocId, Origin, Schema, Tx};
    use serde_json::Map;

    use super::*;

    struct Doc {
        state: KdmState,
        saved: SavedState,
    }

    impl Doc {
        fn new() -> Self {
            let schema = r#"{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": { "Doc": { "fields": { "title": { "kind": "string" }, "changedAt": { "kind": "string", "optional": true, "bookkeeping": true } } } } }"#;
            let schema = Arc::new(Schema::parse(schema).unwrap());
            let title = Map::from_iter([("title".to_owned(), "".into())]);
            let build = |tx: &mut Tx<'_>| tx.create("Doc", title);
            let (state, _) = KdmState::create_with(schema, DocId::new(), ActorId::random(), &Origin::system("create"), build).unwrap();
            Self { saved: SavedState::opened(&state), state }
        }

        fn title(&mut self, title: &str) {
            let root = self.state.root_id().unwrap();
            self.state.transact(&Origin::person("ann"), |tx| tx.set(&root, "title", title.into())).unwrap();
            self.saved.changed();
        }

        fn undo(&mut self) {
            assert!(self.state.undo().unwrap().is_done());
            self.saved.stepped(&self.state);
        }

        fn redo(&mut self) {
            assert!(self.state.redo().unwrap().is_done());
            self.saved.stepped(&self.state);
        }
    }

    #[test]
    fn an_undo_or_a_redo_back_to_what_the_file_holds_leaves_nothing_unsaved() {
        let mut doc = Doc::new();
        assert!(!doc.saved.unsaved());
        doc.title("a");
        assert!(doc.saved.unsaved());
        doc.undo();
        assert!(!doc.saved.unsaved());
        doc.redo();
        assert!(doc.saved.unsaved());
        doc.saved.gave(&doc.state);
        assert!(doc.saved.unsaved(), "the bytes are not in the file yet");
        doc.saved.saved(&doc.state);
        assert!(!doc.saved.unsaved());
        doc.undo();
        assert!(doc.saved.unsaved(), "the file holds what was undone");
        doc.redo();
        assert!(!doc.saved.unsaved());
    }

    #[test]
    fn a_change_made_while_a_save_is_under_way_is_unsaved() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.title("b");
        doc.saved.saved(&doc.state);
        assert!(doc.saved.unsaved());
        doc.undo();
        assert!(!doc.saved.unsaved(), "the file holds `a`");
    }

    /// The host tells nothing of a save when the document changed while it was written: nobody here knows
    /// what the file holds until the next one.
    #[test]
    fn a_save_that_is_not_answered_leaves_the_document_unsaved() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.title("b");
        doc.undo();
        doc.undo();
        assert!(doc.saved.unsaved(), "the file may hold `a`");
        doc.saved.gave(&doc.state);
        doc.saved.saved(&doc.state);
        assert!(!doc.saved.unsaved());
    }

    /// A save that was not answered may have reached the file, and one after it that fails takes nothing of
    /// that back: undone to what the file held before both, the document is not known to be what it holds.
    #[test]
    fn a_failed_save_after_one_that_is_not_answered_leaves_the_document_unsaved() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.undo();
        doc.saved.gave(&doc.state);
        doc.saved.dropped();
        doc.redo();
        doc.undo();
        assert!(doc.saved.unsaved(), "the file may hold `a`");
        doc.saved.gave(&doc.state);
        doc.saved.saved(&doc.state);
        assert!(!doc.saved.unsaved());
        doc.redo();
        doc.undo();
        assert!(!doc.saved.unsaved());
    }

    /// The first save of a text was not answered, and the same text saved again fails: the first may be in the file.
    #[test]
    fn a_failed_save_of_the_same_text_takes_nothing_of_the_first_back() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.title("b");
        doc.undo();
        doc.saved.gave(&doc.state);
        doc.saved.dropped();
        doc.undo();
        assert!(doc.saved.unsaved(), "the file may hold `a`");
    }

    /// Undone to what the file holds while a save is written, and the save fails: the file holds that still.
    #[test]
    fn a_save_that_fails_after_an_undo_to_the_file_leaves_nothing_unsaved() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.undo();
        assert!(doc.saved.unsaved(), "`a` may be written yet");
        doc.saved.dropped();
        assert!(!doc.saved.unsaved());
        // Changed after the undo, it is not what the file holds.
        doc.title("b");
        doc.saved.gave(&doc.state);
        doc.undo();
        doc.title("c");
        doc.saved.dropped();
        assert!(doc.saved.unsaved());
    }

    /// Stored comments are taken in while a save is written: its answer is about the bytes given, and what was
    /// written since is not in the file.
    #[test]
    fn the_answer_to_a_save_is_about_its_bytes_whatever_was_taken_in_meanwhile() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.saved.took_in(&doc.state, false);
        doc.title("b");
        doc.saved.saved(&doc.state);
        assert!(doc.saved.unsaved(), "the file holds `a`");
        doc.undo();
        assert!(!doc.saved.unsaved());
    }

    /// The time of the last change is a stamp, not content (`KitModel` M4d): an undo while others edit
    /// leaves it, and the document is what its file holds all the same.
    #[test]
    fn a_time_the_undo_leaves_is_nothing_to_save() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.undo();
        let root = doc.state.root_id().unwrap();
        doc.state.transact(&Origin::system("time"), |tx| tx.set(&root, "changedAt", "2026-12-27T00:00:00Z".into())).unwrap();
        doc.saved.stepped(&doc.state);
        assert!(!doc.saved.unsaved());
    }

    /// A save is under way when its file, which does not hold it yet, is read again: it may be written after that.
    #[test]
    fn a_save_that_may_come_after_the_file_was_read_again_leaves_the_document_unsaved() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.undo();
        doc.saved.took_in(&doc.state, true);
        assert!(doc.saved.unsaved(), "`a` may be written yet");
        doc.title("b");
        doc.undo();
        assert!(doc.saved.unsaved());
        // Another save, which fails, says nothing of the first.
        doc.saved.gave(&doc.state);
        doc.saved.dropped();
        assert!(doc.saved.unsaved());
        doc.saved.gave(&doc.state);
        doc.saved.saved(&doc.state);
        assert!(!doc.saved.unsaved());
    }

    /// The same of a save another one followed before the file was read again.
    #[test]
    fn a_save_another_followed_may_still_come_after_the_file_was_read_again() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.undo();
        doc.saved.gave(&doc.state);
        doc.saved.took_in(&doc.state, true);
        assert!(doc.saved.unsaved(), "`a` may be written yet");
        doc.saved.gave(&doc.state);
        doc.saved.saved(&doc.state);
        assert!(!doc.saved.unsaved());
    }

    /// What the file holds is given twice and only the second save is told to have failed: the first may yet be
    /// written over another file read in its place, and is nothing to one that is the same.
    #[test]
    fn a_save_of_what_the_file_held_may_still_come_after_another_file_was_read() {
        let mut doc = Doc::new();
        doc.saved.gave(&doc.state);
        doc.saved.gave(&doc.state);
        doc.saved.dropped();
        doc.saved.took_in(&doc.state, true);
        assert!(!doc.saved.unsaved(), "it is the same file");
        doc.title("b");
        doc.saved.took_in(&doc.state, true);
        assert!(doc.saved.unsaved(), "what the file held before may be written over `b` yet");
        doc.saved.gave(&doc.state);
        doc.saved.saved(&doc.state);
        assert!(!doc.saved.unsaved());
    }

    /// Whatever became of a save of what the file held already, the file holds that.
    #[test]
    fn a_save_of_what_the_file_holds_needs_no_answer() {
        let mut doc = Doc::new();
        doc.saved.gave(&doc.state);
        doc.title("a");
        doc.undo();
        assert!(!doc.saved.unsaved());
        doc.saved.gave(&doc.state);
        doc.saved.dropped();
        doc.title("b");
        doc.undo();
        assert!(!doc.saved.unsaved());
    }

    #[test]
    fn what_a_failed_save_gave_is_not_what_the_file_holds() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.gave(&doc.state);
        doc.saved.dropped();
        assert!(doc.saved.unsaved());
        doc.undo();
        assert!(!doc.saved.unsaved());
        doc.redo();
        assert!(doc.saved.unsaved());
        // The file is read again: a later answer is not about the bytes of the save before it.
        doc.saved.gave(&doc.state);
        doc.saved.took_in(&doc.state, true);
        doc.title("b");
        doc.undo();
        assert!(!doc.saved.unsaved());
    }

    /// The document is what the file holds and a change of its own: an undo of that change is not told to be
    /// what the file holds, for the state it was made on is not.
    #[test]
    fn a_document_that_took_in_its_file_beside_its_own_changes_is_unsaved() {
        let mut doc = Doc::new();
        doc.title("a");
        doc.saved.took_in(&doc.state, false);
        assert!(doc.saved.unsaved());
        doc.undo();
        assert!(doc.saved.unsaved());
        doc.saved.saved(&doc.state);
        assert!(!doc.saved.unsaved());
    }
}
