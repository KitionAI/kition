// Copied from kition-sdk crates/kition-kits/src/tools/outside.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Changes made to a file outside the agent's calls: by a person, another agent, or a script.
//!
//! An agent that remembers "slide 20" goes wrong silently when someone else deletes or inserts
//! slides before it: the number then names another slide, and an id it read there may exist on
//! that slide too. A position retained from an earlier observation can become stale;
//! a kit that reads the changed file again may also number its parts anew.
//! So the tools make such a change visible: the server remembers the file as it was when the
//! agent's last call on it ended, the first read after it changed says so, and the next write
//! (`<prefix>_run` or `<prefix>_batch`) is refused once rather than run against whatever is now at
//! the place the agent remembers; a read does not clear that. A call that passes `basis` is told
//! instead what changed (`others`), and the notice is dropped.
//!
//! The host's own calls (a system origin) are told apart, once, and refused nothing: they leave the
//! agents' notice and refusal where they are. A caller of either kind that never called on the file
//! remembers nothing of it, and is told nothing.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};

#[derive(Default)]
struct Seen {
    /// Size and modification time when the agent's last call on the file ended.
    fingerprint: Option<(u64, u128)>,
    /// The document's one-line summary then (`22 slides, 960 × 540 pt`).
    summary: Option<String>,
    /// A change found and not yet reported by a read.
    report: Option<Outside>,
    /// A change found and not yet refused to a write.
    refusal: Option<Outside>,
    /// A change found and not yet told to the host (its system calls).
    host: Option<Outside>,
    /// Whether an agent, and whether the host, has called on the file.
    by_agent: bool,
    by_host: bool,
    /// The document the kit held for the file when the agent's last call on it ended.
    served: Option<Served>,
}

/// The document an agent's call left, in the state it left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Served {
    pub(crate) document: String,
    pub(crate) state: super::reads::State,
}

fn table() -> &'static Mutex<HashMap<PathBuf, Seen>> {
    static TABLE: OnceLock<Mutex<HashMap<PathBuf, Seen>>> = OnceLock::new();
    TABLE.get_or_init(Default::default)
}

fn fingerprint(file: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(file).ok()?;
    Some((meta.len(), meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()))
}

/// A change made outside the agent's calls, as the next answer reports it.
#[derive(Clone)]
pub(crate) struct Outside {
    pub(crate) summary: String,
    pub(crate) detail: Value,
}

/// Whether the agent has touched `file` through these tools before.
pub(crate) fn known(file: &Path) -> bool {
    table().lock().is_ok_and(|table| table.contains_key(file))
}

/// Whether `file` is no longer as it was when the agent's last call on it ended.
pub(crate) fn moved(file: &Path) -> bool {
    let before = table().lock().ok().and_then(|table| table.get(file).and_then(|seen| seen.fingerprint));
    before.is_some_and(|before| fingerprint(file) != Some(before))
}

/// The document the kit held for `file` when the agent's last call on it ended.
pub(crate) fn last_served(file: &Path) -> Option<Served> {
    table().lock().ok()?.get(file)?.served.clone()
}

/// Remembers the document the kit holds for `file` at the end of a call.
pub(crate) fn served(file: &Path, served: Option<Served>) {
    let Ok(mut table) = table().lock() else { return };
    table.entry(file.to_path_buf()).or_default().served = served;
}

/// Whether `file` changed since the agent's last call on it ended; `now` is the document's summary
/// as the kit reads the file now. `None` when nothing changed.
pub(crate) fn changed(file: &Path, path: &str, now: &str) -> Option<Outside> {
    let (before, was) = {
        let table = table().lock().ok()?;
        let seen = table.get(file)?;
        (seen.fingerprint?, seen.summary.clone())
    };
    if fingerprint(file) == Some(before) {
        return None;
    }
    let what = match &was {
        Some(was) if was != now => format!(": it was {was} and is now {now}"),
        _ => String::new(),
    };
    Some(Outside {
        summary: format!(
            "`{path}` changed outside your calls since your last one (someone else edited it){what}. A slide, page or object you noted before may now be elsewhere or gone, and numbers and ids may name other ones: look again before you edit. Do not undo changes you did not make."
        ),
        detail: json!({ "path": path, "was": was, "now": now }),
    })
}

/// Keeps `found` for the agents' next read to report and their next write to be refused, and for
/// the host's next call to be told: each when it has called on the file before.
pub(crate) fn note(file: &Path, found: &Outside) {
    let Ok(mut table) = table().lock() else { return };
    let seen = table.entry(file.to_path_buf()).or_default();
    if seen.by_agent {
        seen.report = Some(found.clone());
        seen.refusal = Some(found.clone());
    }
    if seen.by_host {
        seen.host = Some(found.clone());
    }
}

/// An agent, or the host (`system`), called on `file`: from now on a change made outside the calls
/// is told to it.
pub(crate) fn called(file: &Path, system: bool) {
    let Ok(mut table) = table().lock() else { return };
    let seen = table.entry(file.to_path_buf()).or_default();
    if system { seen.by_host = true } else { seen.by_agent = true }
}

/// The change the host's call should be told, once; the agents' notice stays.
pub(crate) fn take_for_host(file: &Path) -> Option<Outside> {
    table().lock().ok()?.get_mut(file)?.host.take()
}

/// The change a read should report, once.
pub(crate) fn take_report(file: &Path) -> Option<Outside> {
    table().lock().ok()?.get_mut(file)?.report.take()
}

/// The change a write should be refused for, once; it is then reported.
pub(crate) fn take_refusal(file: &Path) -> Option<Outside> {
    let mut table = table().lock().ok()?;
    let seen = table.get_mut(file)?;
    seen.report = None;
    seen.refusal.take()
}

/// Drops what was kept to report and refuse to an agent: the call was told another way.
pub(crate) fn clear(file: &Path) {
    if let Ok(mut table) = table().lock()
        && let Some(seen) = table.get_mut(file)
    {
        seen.report = None;
        seen.refusal = None;
    }
}

/// Remembers `file` as it is now, at the end of one of the agent's calls, with the document's
/// summary when the answer has one.
pub(crate) fn remember(file: &Path, summary: Option<&str>) {
    let Ok(mut table) = table().lock() else { return };
    let seen = table.entry(file.to_path_buf()).or_default();
    seen.fingerprint = fingerprint(file);
    if let Some(summary) = summary {
        seen.summary = Some(summary.to_owned());
    }
}
