//! What Kition tells an agent on this computer (Codex, Grok, Antigravity,
//! Claude Code) about the workspace: it holds the person's documents, and a
//! file a kit opens is read and changed only through that kit's tools on
//! Kition's MCP server, never as bytes. Each agent gets the same text, in
//! the place it reads instructions from (Codex `additionalContext` and
//! `developerInstructions`, Grok `_meta.rules`, Antigravity
//! `_meta.antigravity.systemPrompt.append`, Claude Code
//! `--append-system-prompt`).

use std::path::Path;

use kition_kits::KitManager;
use kition_kits::tools::{self as kit_tools, Action};

/// The files of one kit and the tools Kition's MCP server offers for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitFiles {
    /// The kit's name, for example `Doc`.
    pub name: String,
    /// Lowercase extensions the kit edits, without the dot.
    pub extensions: Vec<String>,
    /// The kit's tool prefix, for example `doc`.
    pub prefix: String,
    /// Its tools the server offers, by name.
    pub tools: Vec<String>,
}

/// The kits whose tools Kition's MCP server offers, as `tools/list` names them.
pub fn kit_files(kits: Option<&KitManager>) -> Vec<KitFiles> {
    let Some(kits) = kits else {
        return Vec::new();
    };
    let offered: Vec<String> = kit_tools::offered(kits)
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    kits.definitions()
        .filter(|kit| offered.contains(&kit_tools::tool_name(kit, Action::Inspect)))
        .map(|kit| KitFiles {
            name: kit.name.to_owned(),
            extensions: kit.extensions.iter().map(|ext| (*ext).to_owned()).collect(),
            prefix: kit.agent.prefix.to_owned(),
            tools: kit_tools::tool_names(kit)
                .into_iter()
                .filter(|name| offered.contains(name))
                .collect(),
        })
        .collect()
}

/// Whether `path` is a file a kit edits: an agent changes it only through the kit's tools.
pub fn is_kit_file(kits: &[KitFiles], path: &str) -> bool {
    let Some(extension) = Path::new(path.trim())
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
    else {
        return false;
    };
    kits.iter().any(|kit| kit.extensions.contains(&extension))
}

/// How the agent learns which document the person has open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// A chat in Kition's sidebar: each message starts with `<kition-context>`.
    Chat,
    /// The agent's own command line in a terminal: the `open_document` tool
    /// of the `kition-context` server says.
    Terminal,
}

/// The instructions, in English, in "which tool for which job" form. Names only the tools the
/// server offers.
pub fn instructions(kits: &[KitFiles], channel: Channel) -> String {
    let has = |suffix: &str| {
        kits.iter().any(|kit| {
            kit.tools
                .iter()
                .any(|tool| tool == &format!("{}_{suffix}", kit.prefix))
        })
    };
    let mut lines = vec![
        "You are working inside Kition, a document app. The workspace folder holds the person's documents, not a code repository.".to_owned(),
    ];
    if kits.is_empty() {
        lines.push("Kition offers no document tools in this session.".to_owned());
    } else {
        lines.push(
            "Kition's MCP server `kition` has a set of tools for each kind of document, and the server `kition-context` opens and makes documents. Which tool for which job:".to_owned(),
        );
        lines.push(
            "- Read or describe a document: `<kit>_inspect` on its path (its structure and text; `preview: true` adds a picture).".to_owned(),
        );
        lines.push(
            "- Change a document: find command ids with `<kit>_commands`, run them with `<kit>_run`, then call `<kit>_check` and fix what it reports. Edit the document itself: do not pass `draft: true`. A document open in Kition changes live in its editor, where the person sees and can undo it.".to_owned(),
        );
        lines.push(
            "- Make a new document: `new_document` (server `kition-context`) with its extension and a name; Kition makes it empty and opens it, then fill it with `<kit>_run`. Never make or copy a document's file yourself.".to_owned(),
        );
        lines.push(
            "- Any of this works on a document that is not open too: just use the tools on its path. Call `show_document` (server `kition-context`) only to put a document in front of the person, never to read one: the person closes what they do not want to see.".to_owned(),
        );
        if has("create") {
            lines
                .push("- `<kit>_create` also makes a new document, without opening it.".to_owned());
        }
        lines.push("The kits and their files:".to_owned());
        for kit in kits {
            let extensions: Vec<String> =
                kit.extensions.iter().map(|ext| format!(".{ext}")).collect();
            lines.push(format!(
                "- {}: {} -> `{}_*`",
                kit.name,
                extensions.join(", "),
                kit.prefix
            ));
        }
        lines.push(
            "Use these tools for these documents, not your own document, presentation, spreadsheet or PDF skills, scripts or apps. Never unzip, parse, patch or overwrite these files with shell commands, scripts or file edits, even to read them: their contents are only right through the kit's tools. Kition rejects edits to them that do not go through those tools, and the open editor would overwrite such an edit or lose its own changes.".to_owned(),
        );
        // Only a chat shows a reply's links as documents the person clicks.
        if channel == Channel::Chat {
            lines.push(
                "When your reply names a document, or a place in it, write a Markdown link the person can click to go there: `[name](<path>)`, with its path in the workspace between the angle brackets; a slide, a page or a cell as `[name](<path#slide=3>)`, `[name](<path#page=2>)`, `[name](<path#sheet=Budget&cell=B4>)`; one object as `[name](<path#objectId=ID>)`, with the id a tool result gave you. Never make up an id.".to_owned(),
            );
        }
    }
    lines.push(match channel {
        Channel::Chat => "Each message from the person starts with a `<kition-context>` block naming the document they have open and the ones they mention. \"This document\" means the open one; do not ask which.".to_owned(),
        Channel::Terminal => "When the person says \"this document\", call `open_document` (server `kition-context`) to learn which one is open in Kition instead of searching the folder.".to_owned(),
    });
    lines.join("\n")
}

/// The most bytes in one Codex `additionalContext` entry: Codex cuts longer values (about 1,000
/// tokens, counted as UTF-8 bytes / 4).
pub const MAX_CONTEXT_BYTES: usize = 4000;

/// `text` in pieces of at most [`MAX_CONTEXT_BYTES`], split between lines.
pub fn pieces(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        if !current.is_empty() && current.len() + 1 + line.len() > MAX_CONTEXT_BYTES {
            pieces.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }
    if !current.is_empty() {
        pieces.push(current);
    }
    pieces
}

#[cfg(test)]
pub(crate) fn sample_kits() -> Vec<KitFiles> {
    let kit = |name: &str, prefix: &str, extensions: &[&str], create: bool| KitFiles {
        name: name.to_owned(),
        extensions: extensions.iter().map(|ext| (*ext).to_owned()).collect(),
        prefix: prefix.to_owned(),
        tools: ["inspect", "commands", "run", "check"]
            .into_iter()
            .chain(create.then_some("create"))
            .map(|action| format!("{prefix}_{action}"))
            .collect(),
    };
    vec![
        kit("Doc", "doc", &["kdoc", "docx"], true),
        kit("Sheet", "sheet", &["ksheet", "xlsx"], false),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kit_file_is_known_by_its_extension() {
        let kits = sample_kits();
        assert!(is_kit_file(
            &kits,
            "Getting Started/Examples/Quarterly report.docx"
        ));
        assert!(is_kit_file(&kits, "money/Budget.XLSX"));
        assert!(!is_kit_file(&kits, "notes/todo.txt"));
        assert!(!is_kit_file(&kits, "Makefile"));
    }

    #[test]
    fn the_instructions_name_each_kit_and_forbid_raw_edits() {
        let text = instructions(&sample_kits(), Channel::Chat);
        assert!(text.contains("not a code repository"), "{text}");
        assert!(text.contains("- Doc: .kdoc, .docx -> `doc_*`"), "{text}");
        assert!(text.contains("Never unzip"), "{text}");
        assert!(text.contains("`<kit>_create`"), "{text}");
        assert!(text.contains("`new_document`"), "{text}");
        assert!(text.contains("do not pass `draft: true`"), "{text}");
        assert!(text.contains("<kition-context>"), "{text}");
        assert!(text.contains("`[name](<path#objectId=ID>)`"), "{text}");
        let terminal = instructions(&sample_kits(), Channel::Terminal);
        assert!(terminal.contains("open_document"), "{terminal}");
        assert!(!terminal.contains("<kition-context>"), "{terminal}");
        assert!(!terminal.contains("objectId"), "{terminal}");
    }

    #[test]
    fn without_kits_no_tool_is_named() {
        let text = instructions(&[], Channel::Chat);
        assert!(!text.contains("_inspect"), "{text}");
        assert!(text.contains("no document tools"), "{text}");
    }

    #[test]
    fn long_text_is_cut_between_lines() {
        let line = "x".repeat(1500);
        let text = [line.as_str(); 5].join("\n");
        let pieces = pieces(&text);
        assert_eq!(pieces.len(), 3);
        assert!(pieces.iter().all(|piece| piece.len() <= MAX_CONTEXT_BYTES));
        assert_eq!(pieces.join("\n"), text);
    }
}
