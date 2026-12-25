// Copied from kition-sdk crates/kition-kits/src/tools/files.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The files a call's commands read, named as the kit reads them.
//!
//! An agent names a file by its workspace path, whatever document the command runs on (KHP A29). A
//! document names one from its own folder: that is how a kit asks its host for the file
//! (`storage.resolve`, engine contract E5) and how it keeps a link to one. The kit cannot tell the
//! two apart, so the harness, which knows the workspace and the document, writes an agent's path in
//! the document's form before the command runs: for `decks/plan.pptx`, `assets/a.png` is
//! `../assets/a.png` and `decks/a.png` is `a.png`. A link the command stores is then right too.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::KitToolError;
use super::context::{Acts, Planned};
use crate::manager::KitManager;

/// The files of one call that were written anew: the document's form, and the path as given.
#[derive(Debug, Default)]
pub(crate) struct Placed(Vec<(String, String)>);

impl Placed {
    /// Writes the files `params` gives `command` to read as the document at `document` (its
    /// workspace path) names them. A path the workspace does not resolve stays as given: it is
    /// refused where the paths are checked (`refuse_files`), or by the kit's host.
    fn params(&mut self, kits: &KitManager, acts: &HashMap<String, Acts>, document: &str, command: &str, params: &mut Map<String, Value>) {
        let Some(declared) = acts.get(command) else { return };
        declared.place_files(params, &mut |given| {
            let placed = from_document(document, &kits.workspace_path(given)?);
            if placed == given {
                return None;
            }
            self.0.push((placed.clone(), given.to_owned()));
            Some(placed)
        });
    }

    /// [`Placed::params`] of each planned step.
    pub(crate) fn planned(&mut self, kits: &KitManager, acts: &HashMap<String, Acts>, document: &str, steps: &mut [Planned]) {
        for step in steps {
            self.params(kits, acts, document, &step.command, &mut step.params);
        }
    }

    /// [`Placed::params`] of each call in `calls`: a run's steps (`name` is `command`) or a
    /// batch's `command` operations (`id`).
    pub(crate) fn calls(&mut self, kits: &KitManager, acts: &HashMap<String, Acts>, document: &str, name: &str, calls: &mut [Value]) {
        for call in calls {
            let Some(command) = call.get(name).and_then(Value::as_str).map(str::to_owned) else { continue };
            if let Some(params) = call.get_mut("params").and_then(Value::as_object_mut) {
                self.params(kits, acts, document, &command, params);
            }
        }
    }

    /// `error` with a file it names by a path through `..` named as the agent gave it: such a path
    /// is the document's, and refused when an agent gives it.
    pub(crate) fn as_given(&self, mut error: KitToolError) -> KitToolError {
        for (placed, given) in self.0.iter().filter(|(placed, _)| placed.starts_with("../")) {
            error.message = error.message.replace(placed.as_str(), given);
        }
        error
    }
}

/// The calls of a run or a batch ([`Placed::calls`]) as `refuse_files` reads them, each at its
/// place; an operation that is no command is none it knows.
pub(crate) fn named(calls: &[Value], name: &str) -> Vec<Planned> {
    calls
        .iter()
        .map(|call| Planned {
            command: call[name].as_str().unwrap_or_default().to_owned(),
            params: call["params"].as_object().cloned().unwrap_or_default(),
            set: None,
            go: None,
            name: None,
        })
        .collect()
}

/// `file`, a workspace path, as the document at the workspace path `document` names it.
fn from_document(document: &str, file: &str) -> String {
    let folders: Vec<&str> = document.rsplit_once('/').map_or_else(Vec::new, |(folder, _)| folder.split('/').collect());
    let parts: Vec<&str> = file.split('/').collect();
    // The last part is the file's name, never a folder both are in.
    let shared = folders.iter().zip(&parts[..parts.len() - 1]).take_while(|(folder, part)| folder == part).count();
    let mut placed = vec![".."; folders.len() - shared];
    placed.extend(&parts[shared..]);
    placed.join("/")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_file_is_named_from_the_documents_folder() {
        for (document, file, placed) in [
            ("plan.pptx", "a.png", "a.png"),
            ("plan.pptx", "assets/a.png", "assets/a.png"),
            ("decks/plan.pptx", "assets/a.png", "../assets/a.png"),
            ("decks/plan.pptx", "a.png", "../a.png"),
            ("decks/plan.pptx", "decks/a.png", "a.png"),
            ("decks/plan.pptx", "decks/media/a.png", "media/a.png"),
            ("decks/2026/plan.pptx", "decks/media/a.png", "../media/a.png"),
            ("decks/2026/plan.pptx", "decks/2026", "../2026"),
            ("a/b/plan.pptx", "c/b/a.png", "../../c/b/a.png"),
        ] {
            assert_eq!(from_document(document, file), placed, "{file} in {document}");
            // The host finds the same file by it (`kition_kit::host::resolve_lent_path`).
            let folder = document.rsplit_once('/').map_or("", |(folder, _)| folder);
            assert_eq!(kition_kit::host::resolve_lent_path(folder, placed).as_deref(), Ok(file), "{placed} in {document}");
        }
    }

    /// Every form a command declares a file it reads in: a parameter, a list, a `oneOf` branch and
    /// a member of an object. What is no file, names a file to write, is a host's handle or lies
    /// outside the workspace stays as given.
    #[test]
    fn a_calls_files_are_written_as_the_document_names_them() {
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let workspace = std::fs::canonicalize(root.path()).unwrap_or_else(|error| panic!("{error}"));
        std::fs::create_dir_all(workspace.join("assets")).unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(workspace.join("assets/b.png"), b"x").unwrap_or_else(|error| panic!("{error}"));
        let kits = KitManager::new(Some(workspace.clone()), Vec::new());
        let read = json!({ "type": "string", "x-khp-file": { "access": "read" } });
        let acts = HashMap::from([(
            "media.add".to_owned(),
            Acts::of(&json!({ "properties": {
                "path": read.clone(),
                "paths": { "type": "array", "items": read.clone() },
                "source": { "oneOf": [{ "type": "integer" }, read.clone()] },
                "picture": { "type": "object", "properties": { "path": read, "name": { "type": "string" } } },
                "to": { "type": "string", "x-khp-file": { "access": "create" } },
                "text": { "type": "string" }
            } })),
        )]);
        let inside = workspace.join("assets/b.png").to_string_lossy().into_owned();
        let new = workspace.join("assets/new.png").to_string_lossy().into_owned();
        let given = json!({
            "path": "assets/a.png", "paths": ["decks/c.png", inside, new, 3], "source": "assets/d.png",
            "picture": { "path": "assets/e.png", "name": "assets/e.png" }, "to": "assets/out.png", "text": "assets/a.png"
        });
        let mut steps = [json!({ "command": "media.add", "params": given }), json!({ "command": "other", "params": { "path": "assets/a.png" } })];
        let mut placed = Placed::default();
        placed.calls(&kits, &acts, "decks/plan.pptx", "command", &mut steps);
        assert_eq!(
            steps[0]["params"],
            json!({
                "path": "../assets/a.png", "paths": ["c.png", "../assets/b.png", "../assets/new.png", 3], "source": "../assets/d.png",
                "picture": { "path": "../assets/e.png", "name": "assets/e.png" }, "to": "assets/out.png", "text": "assets/a.png"
            })
        );
        assert_eq!(steps[1]["params"]["path"], "assets/a.png", "a command that declares no file");
        let told = placed.as_given(KitToolError::invalid("../assets/a.png: no such file"));
        assert_eq!(told.message, "assets/a.png: no such file", "an error names the file as the agent did");
        for kept in ["../assets/a.png", "/outside/a.png", "assets/../a.png", ".hidden/a.png", "fh_1", ""] {
            let mut steps = [json!({ "command": "media.add", "params": { "path": kept } })];
            Placed::default().calls(&kits, &acts, "decks/plan.pptx", "command", &mut steps);
            assert_eq!(steps[0]["params"]["path"], kept);
        }
    }
}
