// Copied from kition-sdk crates/kition-kit/src/session/saved.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Whether a document has unsaved changes (engine contract E4), kept in one place for every kit whose
//! document is a KDM state.

use std::cell::RefCell;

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
    unsaved: bool,
}

impl SavedState {
    /// A document opened from its file, or read again whole: `state` is what the file holds.
    pub fn opened(state: &KdmState) -> Self {
        Self { file: copy(state), ..Self::default() }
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
        self.unsaved = true;
    }

    /// An undo, a redo or a step taken back made the document `state`, or a live submission was answered.
    pub fn stepped(&mut self, state: &KdmState) {
        let known = self.given.get_mut().is_none();
        self.unsaved = !(known && self.file.as_ref().is_some_and(|file| state.same_state(file)));
    }

    /// [`crate::KitDocument::save`] gave the bytes of `state` for the file.
    pub fn gave(&self, state: &KdmState) {
        *self.given.borrow_mut() = copy(state);
    }

    /// [`crate::KitDocument::mark_saved`]: the bytes given last are in the file. The document, `state` now, may
    /// have changed since.
    pub fn saved(&mut self, state: &KdmState) {
        match self.given.take() {
            Some(given) => {
                self.file = Some(given);
                self.stepped(state);
            }
            None => *self = Self::opened(state),
        }
    }

    /// [`crate::KitDocument::save_dropped`]: the bytes given last did not reach the file, which holds what it
    /// held before.
    pub fn dropped(&mut self) {
        self.given.take();
    }

    /// The document took in what its file, the stored KDM state or its stored comments hold beside it, and is
    /// `state` now. `same`: it is nothing but what they hold. Otherwise the document has changes of its own on
    /// top, and no undo comes back to what the file holds: that would take back what was taken in.
    pub fn took_in(&mut self, state: &KdmState, same: bool) {
        *self = if same { Self::opened(state) } else { Self::new_document() };
    }
}

fn copy(state: &KdmState) -> Option<KdmState> {
    state.fork(state.actor()).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::Arc;

    use kition_kdm::{ActorId, DocId, ObjectId, Origin, Schema};

    use super::*;

    struct Doc {
        state: KdmState,
        saved: SavedState,
    }

    impl Doc {
        fn new() -> Self {
            let schema = r#"{ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": { "Doc": { "fields": { "title": { "kind": "string" } } } } }"#;
            let state = KdmState::create(Arc::new(Schema::parse(schema).unwrap()), DocId::new(), ActorId::random()).unwrap();
            Self { saved: SavedState::opened(&state), state }
        }

        fn title(&mut self, title: &str) {
            self.state.transact(&Origin::person("ann"), |tx| tx.set(&ObjectId::from_string("root"), "title", title.into())).unwrap();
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
