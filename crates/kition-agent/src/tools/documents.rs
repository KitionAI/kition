//! Workspace documents and saved deliverables.

use serde_json::{Value, json};

use crate::attachments::Kind;
use crate::reads;
use crate::run::{Run, ToolOutput, ToolResult, delivered, text_field};
use crate::text::{self, Encoding};
use crate::workspace::{self, parent_folder, sanitize_filename};

const READ_BUDGET: usize = 96 * 1024;

/// Where a new artifact goes when the model gave no folder: next to the
/// active document, else `Agent/<title>`.
pub fn default_folder(active_document: &str, title: &str) -> String {
    let parent = parent_folder(active_document);
    if !parent.is_empty() {
        return parent;
    }
    let stamp = chrono_stamp();
    format!(
        "Agent/{}",
        sanitize_filename(title, &format!("Agent Output {stamp}"))
    )
}

fn chrono_stamp() -> String {
    kition_core::time::to_rfc3339(kition_core::now_millis())
        .chars()
        .filter(char::is_ascii_digit)
        .take(14)
        .collect()
}

pub fn is_editable_document(path: &str) -> bool {
    matches!(
        workspace::extension(path).as_deref(),
        Some("md" | "markdown" | "txt")
    )
}

/// Whether `path` is a note: Markdown, the Note kit's document.
pub fn is_note(path: &str) -> bool {
    matches!(
        workspace::extension(path).as_deref(),
        Some("md" | "markdown")
    )
}

/// Why a text tool does not change the note at `path`: the Note kit edits it (`note_run`).
pub fn note_refusal(path: &str) -> String {
    format!(
        "`{path}` is a note, which the Note kit edits: find its commands with note_commands and change it with note_run. document_write and apply_patch never change a note; artifact_write makes a new one."
    )
}

/// Why a text tool does not change the file at `path`: its bytes are no text it can write back.
pub fn encoding_refusal(path: &str) -> String {
    format!(
        "`{path}` is not text in an encoding Kition can write back (UTF-8, UTF-16 or GBK), so changing it here would damage it. Nothing was written. Ask the person to save it as UTF-8 first."
    )
}

/// Notes in the session's reads what a read of `path` gave the model.
pub fn note_read(run: &Run, path: &std::path::Path, version: Option<reads::Version>) {
    match version {
        Some(version) => run.reads().whole(path, version),
        None => run.reads().start(path),
    }
}

pub async fn read(run: &Run, input: &Value) -> ToolResult {
    let path = text_field(input, "path");
    if path.is_empty() {
        return Err("missing document path".into());
    }
    let kind = Kind::of(&path);
    if kind != Kind::Unknown {
        return Ok(ToolOutput::new(
            format!(
                "`{path}` is a {} file. Its content is already provided in this turn as an attachment \u{2014} do not call document_read on it.",
                kind.as_str()
            ),
            json!({ "path": path, "kind": kind.as_str(), "binary": true }),
        ));
    }
    let read = run.workspace().read_text(&path, READ_BUDGET)?;
    note_read(run, &run.workspace().locate(&path, false)?.1, read.version);
    let chars = read.text.chars().count();
    let complete = !read.truncated;
    let output = json!({
        "path": path,
        "chars": chars,
        "bytes": read.text.len(),
        "total_bytes": read.total_bytes,
        "complete": complete,
    });
    let prefix = if complete {
        "Complete contents"
    } else {
        "Truncated leading contents"
    };
    let saved_as = match read.encoding {
        Some(Encoding::Utf8 | Encoding::Utf8Marked) => String::new(),
        Some(encoding) => format!(", saved as {}", encoding.name()),
        None => ", in an unknown encoding, so it cannot be changed here".to_owned(),
    };
    Ok(ToolOutput {
        summary: format!(
            "{prefix} of `{path}` ({chars} visible characters, {} total bytes{saved_as}, complete={complete}):\n\n{}",
            read.total_bytes, read.text
        ),
        output,
        ..ToolOutput::default()
    })
}

/// Replaces the text of a text file, over the version the session last read of it.
pub async fn write(run: &Run, input: &Value) -> ToolResult {
    let path = text_field(input, "path");
    if path.is_empty() {
        return Err("missing document path".into());
    }
    let Some(content) = input.get("content").and_then(Value::as_str) else {
        return Err("missing document content: pass the whole new text as `content`".into());
    };
    let workspace = run.workspace();
    let (path, absolute) = workspace.locate_existing(&path)?;
    if is_note(&path) {
        return Err(note_refusal(&path).into());
    }
    if !workspace::is_searchable(&path) {
        return Err(format!(
            "document_write replaces the text of a text file (.txt, .csv, .json, .html); `{path}` is not one. Nothing was written. Change a document through the tools of the kit that opens it."
        )
        .into());
    }
    // Held from the check to the write, so another chat does not write between them.
    let mut reads = run.reads();
    let size = std::fs::metadata(&absolute)
        .map_err(|_| "failed to read document".to_owned())?
        .len();
    if size > workspace::MAX_SEARCHED_BYTES {
        return Err(format!(
            "`{path}` has {size} bytes, and document_write replaces files up to {} bytes. Nothing was written. Write the text to a new file instead.",
            workspace::MAX_SEARCHED_BYTES
        )
        .into());
    }
    let current = std::fs::read(&absolute).map_err(|_| "failed to read document".to_owned())?;
    let (_, encoding) = text::decode(&current).ok_or_else(|| encoding_refusal(&path))?;
    reads.check(&path, &absolute, reads::version(&current))?;
    let bytes = text::encode(content, encoding)?;
    workspace.write_existing(&path, &bytes)?;
    reads.whole(&absolute, reads::version(&bytes));
    let output = json!({ "path": path, "operation": "updated", "chars": content.chars().count(), "at": true });
    Ok(ToolOutput {
        deliverables: vec![delivered(&path, &format!("Updated: {path}"))],
        ..ToolOutput::new(format!("Updated document: `{path}`"), output)
    })
}

pub async fn search(run: &Run, input: &Value) -> ToolResult {
    let query = text_field(input, "query");
    if query.is_empty() {
        return Err("missing search query".into());
    }
    let hits = run.workspace().search_text(&query, 8)?;
    let mut rows: Vec<String> = hits
        .iter()
        .map(|hit| format!("- `{}`: {}", hit.path, hit.snippet.replace('\n', " ")))
        .collect();
    if rows.is_empty() {
        rows.push("- No matching documents found".into());
    }
    Ok(ToolOutput::new(
        format!("Document search results:\n{}", rows.join("\n")),
        json!({ "query": query, "results": hits }),
    ))
}

pub async fn list(run: &Run, input: &Value) -> ToolResult {
    let path = text_field(input, "path");
    let entries = run.workspace().list_entries(&path, 100)?;
    let mut rows: Vec<String> = entries
        .iter()
        .map(|entry| {
            if entry.readable {
                format!("- `{}`", entry.path)
            } else {
                format!("- `{}` (binary)", entry.path)
            }
        })
        .collect();
    if rows.is_empty() {
        rows.push("- No files found in this folder".into());
    }
    let label = if path.is_empty() {
        "(workspace root)"
    } else {
        &path
    };
    Ok(ToolOutput::new(
        format!("Files under `{label}`:\n{}", rows.join("\n")),
        json!({ "path": path, "entries": entries }),
    ))
}

pub async fn artifact_write(run: &Run, input: &Value) -> ToolResult {
    let raw = text_field(input, "path");
    if raw.is_empty() {
        return Err("missing path".into());
    }
    let cleaned = workspace::clean_path(&raw, false)?;
    let (folder, filename) = match cleaned.rsplit_once('/') {
        Some((folder, filename)) => (folder.to_owned(), filename.to_owned()),
        None => (String::new(), cleaned.clone()),
    };
    let Some(ext) = workspace::extension(&filename) else {
        return Err("path must include a file extension (.md/.markdown/.txt/.html/.htm)".into());
    };
    match ext.as_str() {
        "md" | "markdown" | "txt" | "html" | "htm" => {}
        "pptx" => {
            return Err("PPTX files are made and edited through the Slide kit".into());
        }
        "docx" | "xlsx" => {
            return Err(format!(
                "DOCX and XLSX generation are not supported by generic Agent tools; use Markdown.{}",
                crate::prompts::kit_guidance()
            ).into());
        }
        other => {
            return Err(format!(
                "unsupported file extension \".{other}\" (supported: .md/.markdown/.txt/.html/.htm)"
            )
            .into());
        }
    }
    let title = filename
        .rsplit_once('.')
        .map_or(filename.as_str(), |(stem, _)| stem)
        .to_owned();
    let folder = if folder.is_empty() {
        default_folder(&run.active_document_path, &title)
    } else {
        folder
    };
    let content = input
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let stored = run
        .workspace()
        .write_new(&folder, &filename, content.as_bytes())?;
    run.reads().whole(
        &run.workspace().locate(&stored, false)?.1,
        reads::version(content.as_bytes()),
    );
    Ok(ToolOutput {
        deliverables: vec![delivered(&stored, &filename)],
        ..ToolOutput::new(
            format!("Saved artifact: `{stored}`"),
            json!({ "path": stored, "extension": format!(".{ext}") }),
        )
    })
}

fn blocked_office(path: &str, mime: &str) -> bool {
    matches!(
        workspace::extension(path).as_deref(),
        Some("docx" | "xlsx" | "pptx")
    ) || matches!(
        mime.to_lowercase().as_str(),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    )
}

pub fn kind_for_mime(mime: &str) -> &'static str {
    let lower = mime.trim().to_lowercase();
    if lower.starts_with("image/") {
        "image"
    } else if lower == "text/html" {
        "html"
    } else if lower == "text/markdown" || lower == "text/plain" {
        "markdown"
    } else {
        "file"
    }
}

pub async fn register_artifact(run: &Run, input: &Value) -> ToolResult {
    let raw = text_field(input, "path");
    if raw.is_empty() {
        return Err("missing path".into());
    }
    let mime = text_field(input, "mime");
    if mime.is_empty() {
        return Err("missing mime".into());
    }
    if blocked_office(&raw, &mime) {
        return Err("DOCX, XLSX, and PPTX creation or registration are not supported by generic Agent tools".into());
    }
    let (relative, absolute) = run.workspace().locate(&raw, false)?;
    let meta =
        std::fs::metadata(&absolute).map_err(|_| format!("file does not exist: {relative}"))?;
    if meta.is_dir() {
        return Err(format!("path is a directory, not a file: {relative}").into());
    }
    let kind = kind_for_mime(&mime);
    let mut title = text_field(input, "title");
    if title.is_empty() {
        let filename = relative.rsplit('/').next().unwrap_or(&relative);
        title = filename
            .rsplit_once('.')
            .map_or(filename, |(stem, _)| stem)
            .to_owned();
    }
    Ok(ToolOutput {
        deliverables: vec![delivered(&relative, &title)],
        ..ToolOutput::new(
            format!("Registered artifact: `{relative}`"),
            json!({ "path": relative, "mime": mime, "kind": kind, "title": title, "bytes": meta.len() }),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_artifact_folders_and_kinds() {
        assert_eq!(default_folder("Notes/plan.md", "x"), "Notes");
        assert!(default_folder("", "Report").starts_with("Agent/Report"));
        assert_eq!(kind_for_mime("image/png"), "image");
        assert_eq!(kind_for_mime("application/pdf"), "file");
        assert!(blocked_office("a.docx", ""));
        assert!(is_editable_document("a.MD"));
        assert!(!is_editable_document("a.html"));
    }

    #[tokio::test]
    async fn document_write_refuses_notes_and_updates_text_files() {
        let fixture = crate::providers::testing::fixture("document");
        let root = fixture.run.workspace().root().to_path_buf();
        std::fs::write(root.join("plan.md"), "old").unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(root.join("plan.txt"), "old").unwrap_or_else(|err| panic!("{err}"));

        let refused = write(
            &fixture.run,
            &json!({ "path": "./plan.md", "content": "new" }),
        )
        .await
        .err()
        .map(|error| error.message)
        .unwrap_or_default();
        assert!(refused.contains("note_run"), "{refused}");
        assert_eq!(
            std::fs::read_to_string(root.join("plan.md")).unwrap_or_default(),
            "old"
        );

        read(&fixture.run, &json!({ "path": "plan.txt" }))
            .await
            .unwrap_or_else(|err| panic!("{}", err.message));
        let written = write(
            &fixture.run,
            &json!({ "path": "plan.txt", "content": "new" }),
        )
        .await
        .unwrap_or_else(|err| panic!("{}", err.message));
        assert_eq!(written.output["path"], "plan.txt");
        assert_eq!(
            std::fs::read_to_string(root.join("plan.txt")).unwrap_or_default(),
            "new"
        );
        assert!(
            write(
                &fixture.run,
                &json!({ "path": "missing.txt", "content": "x" })
            )
            .await
            .is_err(),
            "document_write only updates existing documents"
        );
    }

    /// A run of a test agent with `files` in its workspace.
    fn setup(files: &[(&str, &[u8])]) -> crate::providers::testing::Fixture {
        let fixture = crate::providers::testing::fixture("document");
        for (path, bytes) in files {
            std::fs::write(fixture.run.workspace().root().join(path), bytes)
                .unwrap_or_else(|error| panic!("{error}"));
        }
        fixture
    }

    fn bytes(run: &Run, path: &str) -> Vec<u8> {
        std::fs::read(run.workspace().root().join(path)).unwrap_or_default()
    }

    async fn refusal(run: &Run, input: Value) -> String {
        write(run, &input)
            .await
            .err()
            .map(|error| error.message)
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn document_write_needs_a_path_and_a_content() {
        let mut fixture = setup(&[("plan.txt", b"old")]);
        fixture.run.active_document_path = "plan.txt".into();
        for input in [
            json!({}),
            json!({ "path": "plan.txt" }),
            json!({ "path": "plan.txt", "content": null }),
            json!({ "content": "new" }),
        ] {
            let message = refusal(&fixture.run, input.clone()).await;
            assert!(message.contains("missing document"), "{input}: {message}");
        }
        assert_eq!(bytes(&fixture.run, "plan.txt"), b"old");
        read(&fixture.run, &json!({ "path": "plan.txt" }))
            .await
            .unwrap_or_else(|error| panic!("{}", error.message));
        let emptied = json!({ "path": "plan.txt", "content": "" });
        assert_eq!(refusal(&fixture.run, emptied).await, "");
        assert_eq!(bytes(&fixture.run, "plan.txt"), b"");
    }

    #[tokio::test]
    async fn document_write_leaves_a_file_that_is_no_text_alone() {
        let zip = b"PK\x03\x04\x14\x00\x06\x00";
        let fixture = setup(&[
            ("report.docx", zip),
            ("deck.kslide", b"{}"),
            ("renamed.txt", zip),
        ]);
        for (path, before) in [
            ("report.docx", zip.as_slice()),
            ("deck.kslide", b"{}"),
            ("renamed.txt", zip),
        ] {
            let message = refusal(&fixture.run, json!({ "path": path, "content": "text" })).await;
            assert!(message.contains("Nothing was written"), "{path}: {message}");
            assert_eq!(bytes(&fixture.run, path), before, "{path}");
        }
    }

    #[tokio::test]
    async fn document_write_does_not_read_a_file_of_any_size() {
        let fixture = setup(&[("huge.csv", b"")]);
        let size = workspace::MAX_SEARCHED_BYTES + 1;
        std::fs::File::options()
            .write(true)
            .open(fixture.run.workspace().root().join("huge.csv"))
            .and_then(|file| file.set_len(size))
            .unwrap_or_else(|error| panic!("{error}"));
        let message = refusal(&fixture.run, json!({ "path": "huge.csv", "content": "a" })).await;
        assert!(message.contains("Nothing was written"), "{message}");
        let kept = std::fs::metadata(fixture.run.workspace().root().join("huge.csv"));
        assert_eq!(kept.map(|meta| meta.len()).ok(), Some(size));
    }

    #[tokio::test]
    async fn document_write_does_not_replace_what_was_saved_after_the_read() {
        let mut fixture = setup(&[("notes.txt", b"one")]);
        let path = json!({ "path": "notes.txt" });
        read(&fixture.run, &path)
            .await
            .unwrap_or_else(|error| panic!("{}", error.message));
        std::fs::write(
            fixture.run.workspace().root().join("notes.txt"),
            "one, and the person's paragraph",
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let revised = json!({ "path": "./notes.txt", "content": "ONE" });
        let message = refusal(&fixture.run, revised.clone()).await;
        assert!(
            message.contains("has changed since you read it"),
            "{message}"
        );
        assert_eq!(
            bytes(&fixture.run, "notes.txt"),
            b"one, and the person's paragraph"
        );

        // Read again, it is written; and again, over the agent's own text.
        read(&fixture.run, &path)
            .await
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(refusal(&fixture.run, revised.clone()).await, "");
        assert_eq!(refusal(&fixture.run, revised.clone()).await, "");

        // A chat that has not read the file in this process reads it first.
        fixture.run.session_id += 1;
        let message = refusal(&fixture.run, revised).await;
        assert!(message.contains("document_read before"), "{message}");
    }

    #[tokio::test]
    async fn document_write_does_not_replace_a_file_it_has_not_read() {
        let fixture = setup(&[("notes.txt", b"the person's text")]);
        let revised = json!({ "path": "notes.txt", "content": "new" });
        let message = refusal(&fixture.run, revised.clone()).await;
        assert!(message.contains("document_read before"), "{message}");
        assert_eq!(bytes(&fixture.run, "notes.txt"), b"the person's text");

        read(&fixture.run, &json!({ "path": "notes.txt" }))
            .await
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(refusal(&fixture.run, revised).await, "");
    }

    #[tokio::test]
    async fn document_write_does_not_drop_the_rest_of_a_file_read_in_part() {
        let long = "line\n".repeat(READ_BUDGET / 5 + 10);
        let fixture = setup(&[("long.txt", long.as_bytes())]);
        let seen = read(&fixture.run, &json!({ "path": "long.txt" }))
            .await
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(seen.output["complete"], false);
        let message = refusal(
            &fixture.run,
            json!({ "path": "long.txt", "content": "LINE\n" }),
        )
        .await;
        assert!(message.contains("only the first part"), "{message}");
        assert_eq!(bytes(&fixture.run, "long.txt"), long.as_bytes());
    }

    #[tokio::test]
    async fn a_text_file_keeps_its_encoding() {
        let (gbk, _, _) = encoding_rs::GBK.encode("\u{4f60}\u{597d}\u{4e16}\u{754c}\r\n");
        let fixture = setup(&[("gbk.txt", &gbk), ("western.txt", b"caf\xe9\r\n")]);
        let seen = read(&fixture.run, &json!({ "path": "gbk.txt" }))
            .await
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert!(
            seen.summary.contains("\u{4f60}\u{597d}\u{4e16}\u{754c}"),
            "{}",
            seen.summary
        );
        let revised = "\u{4f60}\u{597d}\r\n";
        assert_eq!(
            refusal(
                &fixture.run,
                json!({ "path": "gbk.txt", "content": revised })
            )
            .await,
            ""
        );
        assert_eq!(
            bytes(&fixture.run, "gbk.txt"),
            encoding_rs::GBK.encode(revised).0.as_ref()
        );

        let message = refusal(
            &fixture.run,
            json!({ "path": "western.txt", "content": "caf\u{e9} noir" }),
        )
        .await;
        assert!(message.contains("encoding"), "{message}");
        assert_eq!(bytes(&fixture.run, "western.txt"), b"caf\xe9\r\n");
    }
}
