//! The `apply_patch` envelope format:
//!
//! ```text
//! *** Begin Patch
//! *** Add File: <path>       (+ lines follow)
//! *** Delete File: <path>
//! *** Update File: <path>    (optional *** Move to: <path>, then @@ hunks)
//! *** End Patch
//! ```

use serde_json::{Value, json};

use super::documents::{encoding_refusal, is_note, note_refusal};
use super::staged::Staged;
use crate::run::{Run, ToolOutput, ToolResult, bool_field, text_field};
use crate::text;

#[derive(Debug, Clone, PartialEq)]
enum Hunk {
    Add {
        path: String,
        contents: String,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        move_to: String,
        chunks: Vec<Chunk>,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Chunk {
    context: String,
    old: Vec<String>,
    new: Vec<String>,
    /// The context lines, by their place in `old` and in `new`.
    kept: Vec<(usize, usize)>,
    end_of_file: bool,
}

fn parse_error(message: impl Into<String>, line: usize) -> String {
    if line > 0 {
        format!("invalid hunk at line {line}: {}", message.into())
    } else {
        format!("invalid patch: {}", message.into())
    }
}

fn body_lines(patch: &str) -> Result<Vec<&str>, String> {
    let lines: Vec<&str> = patch.trim().split('\n').collect();
    let check = |lines: &[&str]| -> Result<(), String> {
        if lines.len() < 2 || lines[0].trim() != "*** Begin Patch" {
            return Err(parse_error(
                "The first line of the patch must be '*** Begin Patch'",
                0,
            ));
        }
        if lines[lines.len() - 1].trim() != "*** End Patch" {
            return Err(parse_error(
                "The last line of the patch must be '*** End Patch'",
                0,
            ));
        }
        Ok(())
    };
    match check(&lines) {
        Ok(()) => Ok(lines[1..lines.len() - 1].to_vec()),
        Err(error) => {
            // Tolerate a heredoc wrapper around the envelope.
            let heredoc = lines.len() >= 4
                && matches!(lines[0], "<<EOF" | "<<'EOF'" | "<<\"EOF\"")
                && lines[lines.len() - 1].ends_with("EOF");
            if heredoc {
                let inner = &lines[1..lines.len() - 1];
                check(inner)?;
                return Ok(inner[1..inner.len() - 1].to_vec());
            }
            Err(error)
        }
    }
}

fn parse(patch: &str) -> Result<Vec<Hunk>, String> {
    let mut lines = body_lines(patch)?;
    let mut line_number = 2;
    if let Some(first) = lines.first()
        && let Some(id) = first.trim_start().strip_prefix("*** Environment ID: ")
    {
        if id.trim().is_empty() {
            return Err(parse_error("apply_patch environment_id cannot be empty", 0));
        }
        lines.remove(0);
        line_number = 3;
    }
    let mut hunks = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let first = lines[index].trim();
        if let Some(path) = first.strip_prefix("*** Add File: ") {
            let mut contents = String::new();
            let mut used = 1;
            for line in &lines[index + 1..] {
                let Some(rest) = line.strip_prefix('+') else {
                    break;
                };
                contents.push_str(rest);
                contents.push('\n');
                used += 1;
            }
            hunks.push(Hunk::Add {
                path: path.to_owned(),
                contents,
            });
            index += used;
            line_number += used;
        } else if let Some(path) = first.strip_prefix("*** Delete File: ") {
            hunks.push(Hunk::Delete {
                path: path.to_owned(),
            });
            index += 1;
            line_number += 1;
        } else if let Some(path) = first.strip_prefix("*** Update File: ") {
            let mut used = 1;
            let mut move_to = String::new();
            if let Some(dest) = lines
                .get(index + 1)
                .and_then(|line| line.strip_prefix("*** Move to: "))
            {
                move_to = dest.to_owned();
                used += 1;
            }
            let mut chunks = Vec::new();
            while index + used < lines.len() {
                let line = lines[index + used];
                if line.trim().is_empty() {
                    used += 1;
                    continue;
                }
                if line.starts_with('*') {
                    break;
                }
                let (chunk, consumed) = parse_chunk(
                    &lines[index + used..],
                    line_number + used,
                    chunks.is_empty(),
                )?;
                chunks.push(chunk);
                used += consumed;
            }
            if chunks.is_empty() {
                return Err(parse_error(
                    format!("Update file hunk for path '{path}' is empty"),
                    line_number,
                ));
            }
            hunks.push(Hunk::Update {
                path: path.to_owned(),
                move_to,
                chunks,
            });
            index += used;
            line_number += used;
        } else {
            return Err(parse_error(
                format!(
                    "'{first}' is not a valid hunk header. Valid hunk headers: '*** Add File: {{path}}', '*** Delete File: {{path}}', '*** Update File: {{path}}'"
                ),
                line_number,
            ));
        }
    }
    Ok(hunks)
}

fn parse_chunk(lines: &[&str], line_number: usize, first: bool) -> Result<(Chunk, usize), String> {
    let mut chunk = Chunk::default();
    let start = if lines[0] == "@@" {
        1
    } else if let Some(context) = lines[0].strip_prefix("@@ ") {
        chunk.context = context.to_owned();
        1
    } else if first {
        0
    } else {
        return Err(parse_error(
            format!(
                "Expected update hunk to start with a @@ context marker, got: '{}'",
                lines[0]
            ),
            line_number,
        ));
    };
    if start >= lines.len() {
        return Err(parse_error(
            "Update hunk does not contain any lines",
            line_number + 1,
        ));
    }
    let mut parsed = 0;
    for line in &lines[start..] {
        if *line == "*** End of File" {
            if parsed == 0 {
                return Err(parse_error(
                    "Update hunk does not contain any lines",
                    line_number + 1,
                ));
            }
            chunk.end_of_file = true;
            parsed += 1;
            break;
        }
        if let Some(rest) = line.strip_prefix(' ').or(line.is_empty().then_some("")) {
            chunk.kept.push((chunk.old.len(), chunk.new.len()));
            chunk.old.push(rest.to_owned());
            chunk.new.push(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix('+') {
            chunk.new.push(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix('-') {
            chunk.old.push(rest.to_owned());
        } else {
            if parsed == 0 {
                return Err(parse_error(
                    format!(
                        "Unexpected line found in update hunk: '{line}'. Every line should start with ' ' (context line), '+' (added line), or '-' (removed line)"
                    ),
                    line_number + 1,
                ));
            }
            break;
        }
        parsed += 1;
    }
    Ok((chunk, parsed + start))
}

/// Typographic punctuation folded to ASCII for the loosest match pass.
fn normalise(text: &str) -> String {
    text.trim()
        .chars()
        .map(|c| match c {
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{2018}'..='\u{201B}' => '\'',
            '\u{201C}'..='\u{201F}' => '"',
            '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
            other => other,
        })
        .collect()
}

/// Finds `pattern` in `lines` at or after `start`, exactly first, then with
/// progressively looser whitespace and punctuation matching.
fn seek(lines: &[String], pattern: &[String], start: usize, eof: bool) -> Option<usize> {
    if pattern.is_empty() {
        return Some(start);
    }
    if pattern.len() > lines.len() {
        return None;
    }
    let from = if eof {
        lines.len() - pattern.len()
    } else {
        start
    };
    let last = lines.len() - pattern.len();
    type Equal<'a> = &'a dyn Fn(&str, &str) -> bool;
    let passes: [Equal<'_>; 4] = [
        &|a, b| a == b,
        &|a, b| a.trim_end() == b.trim_end(),
        &|a, b| a.trim() == b.trim(),
        &|a, b| normalise(a) == normalise(b),
    ];
    for equal in passes {
        for index in from..=last {
            if pattern
                .iter()
                .enumerate()
                .all(|(offset, wanted)| equal(&lines[index + offset], wanted))
            {
                return Some(index);
            }
        }
    }
    None
}

/// The text of `path` after `chunks`. Only the lines they add or remove change: a context line,
/// which may match loosely, stays as the file has it, and an added line ends as the file's do.
fn derive(original: &str, path: &str, chunks: &[Chunk]) -> Result<String, String> {
    let mut lines: Vec<String> = original.split('\n').map(str::to_owned).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let returns = lines.iter().filter(|line| line.ends_with('\r')).count();
    let line_end = if returns * 2 > lines.len() { "\r" } else { "" };
    let ended = |line: &str| format!("{}{line_end}", line.trim_end_matches('\r'));
    let mut replacements: Vec<(usize, usize, Vec<String>)> = Vec::new();
    let mut cursor = 0;
    for chunk in chunks {
        if !chunk.context.is_empty() {
            let found = seek(&lines, std::slice::from_ref(&chunk.context), cursor, false)
                .ok_or_else(|| format!("Failed to find context '{}' in {path}", chunk.context))?;
            cursor = found + 1;
        }
        if chunk.old.is_empty() {
            let new = chunk.new.iter().map(|line| ended(line)).collect();
            replacements.push((lines.len(), 0, new));
            continue;
        }
        let mut pattern = chunk.old.as_slice();
        let mut new = chunk.new.as_slice();
        let mut found = seek(&lines, pattern, cursor, chunk.end_of_file);
        if found.is_none() && pattern.last().is_some_and(String::is_empty) {
            pattern = &pattern[..pattern.len() - 1];
            if new.last().is_some_and(String::is_empty) {
                new = &new[..new.len() - 1];
            }
            found = seek(&lines, pattern, cursor, chunk.end_of_file);
        }
        let found = found.ok_or_else(|| {
            format!(
                "Failed to find expected lines in {path}:\n{}",
                chunk.old.join("\n")
            )
        })?;
        let mut new: Vec<String> = new.iter().map(|line| ended(line)).collect();
        for (from, to) in &chunk.kept {
            if let (true, Some(line)) = (*from < pattern.len(), new.get_mut(*to)) {
                line.clone_from(&lines[found + from]);
            }
        }
        replacements.push((found, pattern.len(), new));
        cursor = found + pattern.len();
    }
    replacements.sort_by_key(|replacement| replacement.0);
    for (start, length, new) in replacements.into_iter().rev() {
        let end = (start + length).min(lines.len());
        lines.splice(start..end, new);
    }
    if let Some(last) = lines.last_mut()
        && !last.is_empty()
        && !last.ends_with('\r')
    {
        last.push_str(line_end);
    }
    if lines.last().is_none_or(|last| !last.is_empty()) {
        lines.push(String::new());
    }
    Ok(lines.join("\n"))
}

fn count_lines(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.matches('\n').count() + usize::from(!text.ends_with('\n'))
    }
}

/// Lines added and removed between two texts (LCS on the changed middle).
fn count_diff(old: &str, new: &str) -> (usize, usize) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a = &a[prefix..a.len() - suffix];
    let b = &b[prefix..b.len() - suffix];
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        return (b.len(), a.len());
    }
    let mut row = vec![0_usize; b.len() + 1];
    for x in a {
        let mut diagonal = 0;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if x == y {
                diagonal + 1
            } else {
                above.max(row[j])
            };
            diagonal = above;
        }
    }
    let common = row[b.len()];
    (b.len() - common, a.len() - common)
}

/// Applies a patch, all of it or nothing. A new file and a move never replace a file. A note
/// (Markdown) is the Note kit's document: a hunk that would change an existing note is refused,
/// pointing at `note_run`; a new note may be added.
pub async fn apply(run: &Run, input: &Value) -> ToolResult {
    let patch = text_field(input, "patch");
    if patch.is_empty() {
        return Err("missing patch body".into());
    }
    let dry_run = bool_field(input, "dry_run") || run.execution_mode == "preview";
    let hunks = parse(&patch)?;
    let workspace = run.workspace();
    // Held to the end, so no other write of the agent comes between the plan and its writes.
    let mut reads = run.reads();
    let mut files = Staged::new(workspace);
    let mut ops = Vec::new();
    let mut parts = Vec::new();
    let (mut total_added, mut total_removed) = (0, 0);
    for hunk in hunks {
        let (path, kind, move_to, added, removed) = match hunk {
            Hunk::Add { path, contents } => {
                let (path, absolute) = workspace.locate(&path, false)?;
                if absolute.is_dir() {
                    return Err(format!("cannot add file '{path}': path is a directory").into());
                }
                if is_note(&path) && files.content(&path)?.is_some() {
                    return Err(note_refusal(&path).into());
                }
                let added = count_lines(&contents);
                files.create(&path, contents.into_bytes())?;
                (path, "add", String::new(), added, 0)
            }
            Hunk::Delete { path } => {
                let existing = files
                    .content(&path)?
                    .ok_or_else(|| format!("cannot delete '{path}': file not found"))?;
                let (existing, _) = text::decode(existing).ok_or_else(|| {
                    format!("cannot delete '{path}': a patch deletes text files only")
                })?;
                files.remove(&path)?;
                (path, "delete", String::new(), 0, count_lines(&existing))
            }
            Hunk::Update {
                path,
                move_to,
                chunks,
            } => {
                let (path, _) = workspace.locate(&path, false)?;
                let destination = if move_to.is_empty() {
                    path.clone()
                } else {
                    workspace.locate(&move_to, false)?.0
                };
                if is_note(&path) || is_note(&destination) {
                    return Err(
                        note_refusal(if is_note(&path) { &path } else { &destination }).into(),
                    );
                }
                let original = files
                    .content(&path)?
                    .ok_or_else(|| format!("read {path}: file not found"))?;
                let (original, encoding) =
                    text::decode(original).ok_or_else(|| encoding_refusal(&path))?;
                let updated = derive(&original, &path, &chunks)?;
                let content = text::encode(&updated, encoding)
                    .map_err(|error| format!("cannot change '{path}': {error}"))?;
                if destination == path {
                    files.replace(&path, content)?;
                } else {
                    files.rename(&path, &destination, content)?;
                }
                let (added, removed) = count_diff(&original, &updated);
                (path, "update", move_to, added, removed)
            }
        };
        total_added += added;
        total_removed += removed;
        let verb = match kind {
            "add" => "added".to_owned(),
            "delete" => "deleted".to_owned(),
            _ if !move_to.is_empty() && move_to != path => {
                format!("updated and moved to {move_to}")
            }
            _ => "updated".to_owned(),
        };
        parts.push(format!("{verb} `{path}`"));
        let mut op =
            json!({ "path": path, "kind": kind, "lines_added": added, "lines_removed": removed });
        if !move_to.is_empty() {
            op["move_path"] = json!(move_to);
        }
        ops.push(op);
    }
    if !dry_run {
        files.commit(&mut reads)?;
    }
    let summary = if ops.is_empty() {
        "apply_patch: no changes".to_owned()
    } else {
        let prefix = if dry_run {
            "apply_patch preview"
        } else {
            "apply_patch applied"
        };
        format!(
            "{prefix}: {} \u{b7} +{total_added} \u{2212}{total_removed}",
            parts.join(", ")
        )
    };
    Ok(ToolOutput::new(
        summary,
        json!({ "dry_run": dry_run, "file_ops": ops }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(str::to_owned).collect()
    }

    #[test]
    fn parses_all_hunk_kinds() {
        let hunks = parse(
            "*** Begin Patch\n*** Add File: a.md\n+hello\n*** Delete File: b.md\n*** Update File: c.md\n*** Move to: d.md\n@@ intro\n-old\n+new\n*** End Patch",
        )
        .unwrap_or_default();
        assert_eq!(hunks.len(), 3);
        assert_eq!(
            hunks[0],
            Hunk::Add {
                path: "a.md".into(),
                contents: "hello\n".into()
            }
        );
        let Hunk::Update {
            move_to, chunks, ..
        } = &hunks[2]
        else {
            panic!("expected update");
        };
        assert_eq!(move_to, "d.md");
        assert_eq!(chunks[0].context, "intro");
        assert!(parse("no envelope").is_err());
        assert!(parse("<<EOF\n*** Begin Patch\n*** Delete File: x\n*** End Patch\nEOF").is_ok());
    }

    #[test]
    fn derives_updates_with_loose_matching() {
        let chunks = vec![Chunk {
            old: lines("b \u{2014} c"),
            new: lines("B"),
            ..Chunk::default()
        }];
        assert_eq!(
            derive("a\nb - c\nd\n", "x", &chunks).as_deref(),
            Ok("a\nB\nd\n")
        );
        let append = vec![Chunk {
            new: lines("z"),
            ..Chunk::default()
        }];
        assert_eq!(derive("a", "x", &append).as_deref(), Ok("a\nz\n"));
        let missing = vec![Chunk {
            old: lines("nope"),
            ..Chunk::default()
        }];
        assert!(derive("a\n", "x", &missing).is_err());
    }

    #[test]
    fn counts_changed_lines() {
        assert_eq!(count_diff("a\nb\nc\n", "a\nx\nc\nd\n"), (2, 1));
        assert_eq!(count_lines("a\nb"), 2);
    }

    mod notes {
        use super::*;

        fn setup() -> crate::providers::testing::Fixture {
            let fixture = crate::providers::testing::fixture("document");
            let notes = fixture.run.workspace().root().join("Notes");
            std::fs::create_dir_all(&notes).unwrap_or_else(|err| panic!("{err}"));
            std::fs::write(notes.join("a.md"), "a\nc\n").unwrap_or_else(|err| panic!("{err}"));
            std::fs::write(notes.join("b.txt"), "a\nc\n").unwrap_or_else(|err| panic!("{err}"));
            fixture
        }

        fn read(fixture: &crate::providers::testing::Fixture, path: &str) -> String {
            std::fs::read_to_string(fixture.run.workspace().root().join(path)).unwrap_or_default()
        }

        #[tokio::test]
        async fn a_patch_never_changes_a_note_and_points_at_note_run() {
            let fixture = setup();
            for patch in [
                "*** Begin Patch\n*** Update File: Notes/a.md\n@@\n a\n-c\n+C\n*** End Patch",
                "*** Begin Patch\n*** Add File: Notes/a.md\n+replaced\n*** End Patch",
                "*** Begin Patch\n*** Update File: Notes/b.txt\n*** Move to: Notes/a.md\n@@\n a\n-c\n+C\n*** End Patch",
            ] {
                let error = apply(&fixture.run, &json!({ "patch": patch }))
                    .await
                    .err()
                    .map(|error| error.message)
                    .unwrap_or_default();
                assert!(error.contains("note_run"), "{patch}: {error}");
            }
            assert_eq!(read(&fixture, "Notes/a.md"), "a\nc\n");
            assert_eq!(read(&fixture, "Notes/b.txt"), "a\nc\n");
        }

        #[tokio::test]
        async fn a_patch_adds_a_new_note_and_changes_other_text_files() {
            let fixture = setup();
            let patch = "*** Begin Patch\n*** Add File: Notes/new.md\n+# New\n*** Update File: Notes/b.txt\n@@\n a\n-c\n+C\n*** End Patch";
            apply(&fixture.run, &json!({ "patch": patch }))
                .await
                .unwrap_or_else(|err| panic!("{}", err.message));
            assert_eq!(read(&fixture, "Notes/new.md"), "# New\n");
            assert_eq!(read(&fixture, "Notes/b.txt"), "a\nC\n");
        }
    }

    mod files {
        use super::*;
        use crate::providers::testing::{Fixture, fixture};

        fn setup(files: &[(&str, &[u8])]) -> Fixture {
            let fixture = fixture("document");
            for (path, bytes) in files {
                std::fs::write(fixture.run.workspace().root().join(path), bytes)
                    .unwrap_or_else(|err| panic!("{err}"));
            }
            fixture
        }

        fn bytes(fixture: &Fixture, path: &str) -> Vec<u8> {
            std::fs::read(fixture.run.workspace().root().join(path)).unwrap_or_default()
        }

        fn names(fixture: &Fixture) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(fixture.run.workspace().root())
                .unwrap_or_else(|err| panic!("{err}"))
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        async fn patch(fixture: &Fixture, body: &str) -> Result<ToolOutput, String> {
            let patch = format!("*** Begin Patch\n{body}\n*** End Patch");
            apply(&fixture.run, &json!({ "patch": patch }))
                .await
                .map_err(|error| error.message)
        }

        #[tokio::test]
        async fn a_new_file_or_a_move_never_replaces_a_file() {
            let fixture = setup(&[("a.txt", b"mine\n"), ("b.txt", b"yours\n")]);
            for body in [
                "*** Add File: a.txt\n+new",
                "*** Update File: b.txt\n*** Move to: a.txt\n@@\n-yours\n+theirs",
            ] {
                let error = patch(&fixture, body).await.err().unwrap_or_default();
                assert!(error.contains("exists already"), "{body}: {error}");
            }
            assert_eq!(bytes(&fixture, "a.txt"), b"mine\n");
            assert_eq!(bytes(&fixture, "b.txt"), b"yours\n");
        }

        #[tokio::test]
        async fn a_rename_that_changes_only_the_case_keeps_the_file() {
            let fixture = setup(&[("Budget.txt", b"one\n")]);
            patch(
                &fixture,
                "*** Update File: Budget.txt\n*** Move to: budget.txt\n@@\n-one\n+two",
            )
            .await
            .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(names(&fixture), ["budget.txt"]);
            assert_eq!(bytes(&fixture, "budget.txt"), b"two\n");
        }

        #[tokio::test]
        async fn a_patch_that_fails_leaves_every_file_as_it_was() {
            let fixture = setup(&[("a.txt", b"a\n"), ("b.txt", b"b\n"), ("c.txt", b"c\n")]);
            let error = patch(
                &fixture,
                "*** Add File: new.txt\n+new\n*** Delete File: a.txt\n*** Update File: b.txt\n@@\n-b\n+B\n*** Update File: c.txt\n@@\n-not there\n+C",
            )
            .await
            .err()
            .unwrap_or_default();
            assert!(error.contains("c.txt"), "{error}");
            assert_eq!(names(&fixture), ["a.txt", "b.txt", "c.txt"]);
            assert_eq!(bytes(&fixture, "a.txt"), b"a\n");
            assert_eq!(bytes(&fixture, "b.txt"), b"b\n");
        }

        /// A failure while writing puts back what was already written.
        #[cfg(unix)]
        #[tokio::test]
        async fn a_write_that_fails_puts_the_files_back() {
            use std::os::unix::fs::PermissionsExt;
            let fixture = setup(&[("a.txt", b"a\n")]);
            let locked = fixture.run.workspace().root().join("locked");
            std::fs::create_dir(&locked).unwrap_or_else(|err| panic!("{err}"));
            let mode = |mode| {
                std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode))
                    .unwrap_or_else(|err| panic!("{err}"));
            };
            mode(0o555);
            let result = patch(
                &fixture,
                "*** Add File: new.txt\n+new\n*** Update File: a.txt\n@@\n-a\n+A\n*** Add File: locked/b.txt\n+b",
            )
            .await;
            mode(0o755);
            assert!(result.is_err());
            assert_eq!(names(&fixture), ["a.txt", "locked"]);
            assert_eq!(bytes(&fixture, "a.txt"), b"a\n");
        }

        #[tokio::test]
        async fn a_later_hunk_sees_what_an_earlier_one_did() {
            let fixture = setup(&[("a.txt", b"old\n")]);
            patch(
                &fixture,
                "*** Delete File: a.txt\n*** Add File: a.txt\n+one\n+two\n*** Update File: a.txt\n@@\n-two\n+three",
            )
            .await
            .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(bytes(&fixture, "a.txt"), b"one\nthree\n");
        }

        /// "预算表 / 合计" in GBK: the changed line is written in GBK too, the rest untouched.
        #[tokio::test]
        async fn a_gbk_file_is_changed_in_gbk() {
            let gbk = |text: &str| encoding_rs::GBK.encode(text).0.into_owned();
            let before = "预算表：第一季度\n合计：一百元\n";
            let fixture = setup(&[("budget.txt", &gbk(before))]);
            patch(
                &fixture,
                "*** Update File: budget.txt\n@@\n-合计：一百元\n+合计：两百元",
            )
            .await
            .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(
                bytes(&fixture, "budget.txt"),
                gbk("预算表：第一季度\n合计：两百元\n")
            );
        }

        /// Context lines are found loosely but stay as the file has them, and an added line ends
        /// as the file's lines do.
        #[tokio::test]
        async fn context_lines_stay_as_the_file_has_them() {
            let before = "\u{201c}Hello\u{201d}  \r\nold\r\nlast\r\n";
            let fixture = setup(&[("a.txt", before.as_bytes())]);
            patch(
                &fixture,
                "*** Update File: a.txt\n@@\n \"Hello\"\n-old\n+new\n last",
            )
            .await
            .unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(
                String::from_utf8_lossy(&bytes(&fixture, "a.txt")),
                "\u{201c}Hello\u{201d}  \r\nnew\r\nlast\r\n"
            );
        }

        /// After its own patch the agent may rewrite a file it had read whole, and only such a one.
        #[tokio::test]
        async fn a_patch_keeps_what_the_agent_knows_of_a_file() {
            use crate::tools::documents;
            let fixture = setup(&[("read.txt", b"one\n"), ("part.txt", b"one\n")]);
            documents::read(&fixture.run, &json!({ "path": "read.txt" }))
                .await
                .unwrap_or_else(|error| panic!("{}", error.message));
            let part = fixture.run.workspace().root().join("part.txt");
            documents::note_read(&fixture.run, &part, None);
            patch(
                &fixture,
                "*** Update File: read.txt\n@@\n-one\n+two\n*** Update File: part.txt\n*** Move to: moved.txt\n@@\n-one\n+two",
            )
            .await
            .unwrap_or_else(|error| panic!("{error}"));
            let known = |path: &str| {
                let path = fixture.run.workspace().root().join(path);
                fixture
                    .run
                    .reads()
                    .is(&path, crate::reads::version(b"two\n"))
            };
            assert!(known("read.txt"));
            assert!(!known("moved.txt"));
        }
    }
}
