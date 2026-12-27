// Copied from kition-sdk crates/kition-kits/src/tools/reads.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The last whole read of each document ([`super::guard::objects_from`]), kept for the state it is
//! of ([`State`]): the history, the guard and a change found in the file each compare the same state,
//! and a document of thousands of objects takes a second to read. A document read again from its file,
//! opened again or closed is forgotten here ([`KitManager::replaced`]): its version alone does not
//! tell it from the one before, as a file may keep its KDM state with its version.
//!
//! What a kit derives from files outside the document moves without the version: a change of those
//! ([`super::inputs`]) drops the read.
//!
//! How often a kit read each document again from its file is counted here ([`Reads::generation`]):
//! a kit may answer the version it had for a file with other content, so the count, next to the
//! version, says whether the document is still the one an agent was served.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Map, Value};

use crate::document_data::Incarnation;
use crate::manager::KitManager;

/// How many documents' reads are kept.
const DOCUMENTS: usize = 4;
/// How many objects the kept reads hold together; the newest read is kept whatever it holds.
const OBJECTS: usize = 100_000;

/// The state a read is of, and the one an agent was served ([`super::outside::Served`]): the document
/// as one kit process holds it, how often it was read again, and its object model's version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct State {
    incarnation: Incarnation,
    generation: u64,
    pub(crate) version: String,
}

impl State {
    pub(crate) async fn of(kits: &KitManager, kit_id: &str, document_id: &str) -> Option<Self> {
        // The count before the version: after a reread between the two it is no state the document has.
        let generation = kits.inner.reads.generation(document_id);
        let version = super::model_version(kits, kit_id, document_id).await?;
        Some(Self { incarnation: kits.current_incarnation(document_id).await?, generation, version })
    }

    /// Whether the document was neither read again nor opened again between the two: its versions
    /// are of one history.
    pub(crate) fn continues(&self, earlier: &Self) -> bool {
        self.incarnation == earlier.incarnation && self.generation == earlier.generation
    }
}

/// What is known of the file a document was read from.
#[derive(Default)]
struct Source {
    /// How often the kit read the document again, or may have.
    generation: u64,
    /// The file's version when the kit last read or saved it; `None`: not known.
    stamp: Option<String>,
}

struct Held {
    document: String,
    state: State,
    objects: Arc<Map<String, Value>>,
}

#[derive(Default)]
pub(crate) struct Reads {
    held: Mutex<VecDeque<Held>>,
    sources: Mutex<HashMap<String, Source>>,
}

impl Reads {
    /// How often the kit read `document` again from its file, or may have.
    pub(crate) fn generation(&self, document: &str) -> u64 {
        self.sources.lock().unwrap_or_else(PoisonError::into_inner).get(document).map_or(0, |source| source.generation)
    }

    /// The kit read `document` again, opened it again or closed it: what was read or served of it is
    /// of another document from now on. `stamp` is its file's when that is known.
    pub(crate) fn read_again(&self, document: &str, stamp: Option<String>) {
        let mut sources = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
        let source = sources.entry(document.to_owned()).or_default();
        source.generation += 1;
        source.stamp = stamp;
        drop(sources);
        self.forget(document);
    }

    /// The kit answered an open of `document`, whose file had the versions `before` and `after` it, as the
    /// kit is told them. A kit reads a clean document (`dirty` false) again there when its file changed,
    /// and does not say so: it may have, unless the file is the one it last read or saved. The answer is
    /// whether the document may be one read just now.
    pub(crate) fn opened(&self, document: &str, dirty: bool, before: Option<String>, after: Option<String>) -> bool {
        let mut sources = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(source) = sources.get_mut(document) else {
            // Its first open: nothing was served of it. A file that changed meanwhile has no stamp.
            let stamp = before.filter(|before| after.as_ref() == Some(before));
            sources.insert(document.to_owned(), Source { generation: 0, stamp });
            return !dirty;
        };
        if dirty || (before.is_some() && source.stamp == before && before == after) {
            return false;
        }
        drop(sources);
        self.read_again(document, before.filter(|before| after.as_ref() == Some(before)));
        true
    }

    /// The kit saved `document` to its file, whose version is `stamp` since.
    pub(crate) fn saved(&self, document: &str, stamp: Option<String>) {
        self.sources.lock().unwrap_or_else(PoisonError::into_inner).entry(document.to_owned()).or_default().stamp = stamp;
    }

    /// The objects of `document` in `state`, when that is what was read last of it.
    pub(crate) fn at(&self, document: &str, state: &State) -> Option<Map<String, Value>> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let objects = held.iter().find(|held| held.document == document && held.state == *state).map(|held| Arc::clone(&held.objects))?;
        drop(held);
        Some(Map::clone(&objects))
    }

    pub(crate) fn keep(&self, document: &str, state: State, objects: &Map<String, Value>) {
        let new = Held { document: document.to_owned(), state, objects: Arc::new(objects.clone()) };
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|held| held.document != document);
        held.push_back(new);
        while held.len() > 1 && (held.len() > DOCUMENTS || held.iter().map(|held| held.objects.len()).sum::<usize>() > OBJECTS) {
            held.pop_front();
        }
    }

    /// Drops what was read of `document`, which the kit still holds as it was.
    pub(crate) fn forget(&self, document: &str) {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).retain(|held| held.document != document);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn objects(count: usize) -> Map<String, Value> {
        (0..count).map(|at| (at.to_string(), json!({ "$type": "T" }))).collect()
    }

    fn state(process: &str, version: &str) -> State {
        State { incarnation: Incarnation { namespace: process.to_owned(), wire: "1".to_owned() }, generation: 0, version: version.to_owned() }
    }

    #[test]
    fn a_read_is_answered_for_its_state_alone_and_the_oldest_go_first() {
        let reads = Reads::default();
        let (one, two) = (state("p", "1"), state("p", "2"));
        reads.keep("a", one.clone(), &objects(2));
        assert_eq!(reads.at("a", &one), Some(objects(2)));
        assert_eq!(reads.at("a", &two), None);
        assert_eq!(reads.at("a", &state("q", "1")), None, "the same version in another process is another document");
        assert_eq!(reads.at("b", &one), None, "another document's version is not this one's");
        reads.keep("a", two.clone(), &objects(3));
        assert_eq!(reads.at("a", &one), None, "one read a document");
        for document in ["b", "c", "d", "e"] {
            reads.keep(document, one.clone(), &objects(1));
        }
        assert_eq!(reads.at("a", &two), None);
        assert!(reads.at("b", &one).is_some());
        reads.keep("large", one.clone(), &objects(OBJECTS + 1));
        assert!(reads.at("large", &one).is_some(), "the newest is kept whatever it holds");
        assert_eq!(reads.at("e", &one), None);
        reads.forget("large");
        assert_eq!(reads.at("large", &one), None);
    }

    #[test]
    fn an_open_of_a_changed_file_counts_as_a_reread_and_one_of_the_file_as_it_was_does_not() {
        let reads = Reads::default();
        let at = |stamp: &str| Some(stamp.to_owned());
        reads.opened("a", false, at("1"), at("1"));
        reads.opened("a", false, at("1"), at("1"));
        assert_eq!(reads.generation("a"), 0);
        reads.saved("a", at("2"));
        reads.opened("a", false, at("2"), at("2"));
        assert_eq!(reads.generation("a"), 0, "the kit's own save is no reread");
        reads.opened("a", true, at("3"), at("3"));
        assert_eq!(reads.generation("a"), 0, "unsaved edits are not read over");
        reads.opened("a", false, at("3"), at("3"));
        assert_eq!(reads.generation("a"), 1);
        reads.opened("a", false, at("3"), at("4"));
        assert_eq!(reads.generation("a"), 2, "it changed while the kit opened it");
        reads.opened("a", false, at("4"), at("4"));
        assert_eq!(reads.generation("a"), 3, "which of the two was read is not known");
        reads.read_again("a", None);
        assert_eq!(reads.generation("a"), 4);
        assert_eq!(reads.generation("b"), 0);
    }
}
