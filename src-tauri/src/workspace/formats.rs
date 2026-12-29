//! Which workspace files the desktop lists, opens as text, and saves.
//!
//! Kition knows a few kinds of file itself (Markdown, the office and portable formats, images,
//! media, plain text). Every other kind is a kit's, named by the kit's name (its id without
//! `kit.`), and is read from the kits' manifests (`install_kits`): no kit's extension is written
//! here. The renderer infers the same way (`src/services/workspaceFormats.ts`).

use std::collections::{HashMap, HashSet};
use std::sync::{PoisonError, RwLock};

use kition_workspace::earlier_design::is_retired;

/// The extensions the kits of this build open, lowercase with the dot, each with its kit's name and
/// whether the kit edits it.
static KIT_FORMATS: RwLock<Option<HashMap<String, (String, bool)>>> = RwLock::new(None);

/// The extensions of Kition's own document formats (`native_extensions`), lowercase with the dot.
static NATIVE_FORMATS: RwLock<Option<HashSet<String>>> = RwLock::new(None);

/// The MIME types of Kition's own document formats start with this (`application/vnd.kition.doc+zip`).
const NATIVE_MIME: &str = "application/vnd.kition.";

/// The extensions of a kit manifest's formats that are Kition's own (their `mime` is
/// `application/vnd.kition.*`, as `.kdoc`, `.kboard`, `.ktable`): a document of one refers to
/// its attachments in the asset store and leaves the workspace packed (`package`). The kit's
/// other formats (`.docx`, `.pdf`, `.psd`) are other applications' and carry their own bytes.
fn native_extensions(manifest: &str) -> Vec<String> {
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(manifest) else {
        return Vec::new();
    };
    let formats = manifest
        .get("formats")
        .and_then(serde_json::Value::as_array);
    formats
        .into_iter()
        .flatten()
        .filter(|format| {
            format
                .get("mime")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|mime| mime.to_ascii_lowercase().starts_with(NATIVE_MIME))
        })
        .filter_map(|format| format.get("extensions")?.as_array())
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(|extension| {
            format!(
                ".{}",
                extension.trim_start_matches('.').to_ascii_lowercase()
            )
        })
        .collect()
}

/// The extensions a kit manifest (`kit.json`) opens, with the kit's name: those it edits, and
/// those it only views.
fn manifest_formats(manifest: &str) -> Option<(String, Vec<String>, Vec<String>)> {
    let manifest: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let name = manifest
        .get("id")?
        .as_str()?
        .strip_prefix("kit.")?
        .to_owned();
    let (mut edits, mut views) = (Vec::new(), Vec::new());
    for format in manifest.get("formats")?.as_array()? {
        let viewed = format.get("role").and_then(serde_json::Value::as_str) == Some("view");
        let extensions = format
            .get("extensions")
            .and_then(serde_json::Value::as_array);
        for extension in extensions.into_iter().flatten() {
            if let Some(extension) = extension.as_str() {
                let extension = format!(
                    ".{}",
                    extension.trim_start_matches('.').to_ascii_lowercase()
                );
                if viewed {
                    views.push(extension);
                } else {
                    edits.push(extension);
                }
            }
        }
    }
    Some((name, edits, views))
}

/// Makes the kits of `manifests` (each a `kit.json`) the kits whose files the desktop knows. The
/// first kit that edits an extension gets it; a kit that only views one gets it when none edits it.
pub fn install_kits<S: AsRef<str>>(manifests: &[S]) {
    let kits: Vec<_> = manifests
        .iter()
        .filter_map(|manifest| manifest_formats(manifest.as_ref()))
        .collect();
    let mut formats = HashMap::new();
    for (name, edits, _) in &kits {
        for extension in edits {
            formats
                .entry(extension.clone())
                .or_insert_with(|| (name.clone(), true));
        }
    }
    for (name, _, views) in &kits {
        for extension in views {
            formats
                .entry(extension.clone())
                .or_insert_with(|| (name.clone(), false));
        }
    }
    *KIT_FORMATS.write().unwrap_or_else(PoisonError::into_inner) = Some(formats);
    let native = manifests
        .iter()
        .flat_map(|manifest| native_extensions(manifest.as_ref()))
        .collect();
    *NATIVE_FORMATS
        .write()
        .unwrap_or_else(PoisonError::into_inner) = Some(native);
}

/// The manifests in a kits folder (`<dir>/<kit>-ui/kit.json`), in folder order.
pub fn manifests_in(dir: &std::path::Path) -> Vec<String> {
    let mut folders: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    folders
        .iter()
        .filter_map(|folder| std::fs::read_to_string(folder.join("kit.json")).ok())
        .collect()
}

/// The name of the kit that opens files of `extension` (lowercase, with the dot), and whether it edits
/// them.
fn kit_format(extension: &str) -> Option<(String, bool)> {
    #[cfg(test)]
    tests::install_test_kits();
    KIT_FORMATS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|formats| formats.get(extension).cloned())
}

fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.rfind('.') {
        Some(index) if index > 0 => name[index..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Kition's own format for an extension.
fn host_format(extension: &str) -> Option<&'static str> {
    Some(match extension {
        ".md" | ".markdown" => "markdown",
        ".docx" => "docx",
        ".xlsx" | ".xls" => "xlsx",
        ".pptx" | ".ppt" => "pptx",
        ".pdf" => "pdf",
        ".csv" | ".tsv" => "csv",
        ".json" => "json",
        ".txt" => "text",
        ".html" | ".htm" => "html",
        ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp" | ".svg" => "image",
        ".mp4" | ".mov" | ".webm" => "video",
        ".mp3" | ".wav" | ".m4a" => "audio",
        _ => return None,
    })
}

/// Kition's own format for the path, or the name of the kit that opens it, or `retired` for a file
/// only an earlier Kition opened, or `binary`. Kition only shows images: one that a kit edits (`.svg`)
/// is that kit's.
pub fn infer_format(path: &str) -> String {
    let extension = extension(path);
    let kit = kit_format(&extension);
    match (host_format(&extension), kit) {
        (Some("image"), Some((kit, true))) | (None, Some((kit, _))) => kit,
        (Some(format), _) => format.to_owned(),
        (None, None) if is_retired(extension.trim_start_matches('.')) => "retired".to_owned(),
        (None, None) => "binary".to_owned(),
    }
}

fn has_extension(path: &str, allowed: &[&str]) -> bool {
    let ext = extension(path);
    !ext.is_empty() && allowed.contains(&&ext[1..])
}

pub fn is_editable(path: &str) -> bool {
    has_extension(path, &["md", "markdown"])
}

pub fn is_text(path: &str) -> bool {
    has_extension(
        path,
        &["md", "markdown", "txt", "csv", "tsv", "json", "html", "htm"],
    )
}

pub fn is_supported(path: &str) -> bool {
    infer_format(path) != "binary"
}

/// Whether the file at `path` is of one of Kition's own document formats (`native_extensions`).
pub fn is_native(path: &str) -> bool {
    #[cfg(test)]
    tests::install_test_kits();
    let extension = extension(path);
    NATIVE_FORMATS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|native| native.contains(&extension))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests know every kit: the manifests kept for the kit host's tests.
    pub(super) fn install_test_kits() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let dir = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../crates/kition-kits/tests/fixtures/kits"
            );
            let mut files: Vec<_> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .collect();
            files.sort();
            let manifests: Vec<String> = files
                .iter()
                .filter_map(|file| std::fs::read_to_string(file).ok())
                .collect();
            install_kits(&manifests);
        });
    }

    #[test]
    fn reads_a_kit_s_files_from_its_manifest() {
        let ink = r#"{"id":"kit.ink","formats":[{"extensions":["kink",".INKX"]},{"extensions":["oink","memo"],"role":"view"}]}"#;
        assert_eq!(
            manifest_formats(ink),
            Some((
                "ink".to_owned(),
                vec![".kink".to_owned(), ".inkx".to_owned()],
                vec![".oink".to_owned(), ".memo".to_owned()]
            ))
        );
        assert_eq!(manifest_formats(r#"{"id":"ink","formats":[]}"#), None);
        assert_eq!(manifest_formats("not json"), None);
    }

    #[test]
    fn knows_kition_s_own_formats_by_their_mime_type() {
        let doc = r#"{"id":"kit.doc","formats":[
            {"extensions":["kdoc"],"mime":"application/vnd.kition.doc+zip","role":"edit"},
            {"extensions":["docx"],"mime":"application/vnd.openxmlformats-officedocument.wordprocessingml.document","role":"edit"},
            {"extensions":["html","htm"],"mime":"text/html","role":"view"}]}"#;
        assert_eq!(native_extensions(doc), vec![".kdoc".to_owned()]);
        let table = r#"{"id":"kit.table","formats":[{"extensions":[".KTable"],"mime":"Application/vnd.kition.table+sqlite3"}]}"#;
        assert_eq!(native_extensions(table), vec![".ktable".to_owned()]);
        assert!(
            native_extensions(r#"{"id":"kit.ink","formats":[{"extensions":["kink"]}]}"#).is_empty()
        );
        assert!(native_extensions("not json").is_empty());
        // The kits of this build: their own formats, never another application's.
        for path in [
            "talks/Launch.KSLIDE",
            "plans/Roadmap.kboard",
            "data/Tasks.ktable",
        ] {
            assert!(is_native(path), "{path}");
        }
        for path in [
            "talks/Launch.pptx",
            "a/b.docx",
            "a/b.xlsx",
            "a/b.pdf",
            "art/Cover.psd",
            "a/b.md",
            "a/b.kitable",
            "kslide",
        ] {
            assert!(!is_native(path), "{path}");
        }
    }

    /// regressions/issue-svg-from-the-tree: the list said `image`, so the tree opened an SVG file in the
    /// Viewer, not in the kit that edits it.
    #[test]
    fn an_image_a_kit_edits_is_that_kits_and_every_other_is_shown() {
        assert_eq!(infer_format("art/Logo.SVG"), "design");
        for shown in ["art/a.png", "art/b.jpg", "art/c.gif", "art/d.webp"] {
            assert_eq!(infer_format(shown), "image", "{shown}");
        }
    }

    /// regressions/issue-files-of-kits-that-are-gone: they were in no list, as if they were lost.
    #[test]
    fn a_file_only_an_earlier_kition_opened_stays_listed() {
        for path in [
            "art/Logo.kvector",
            "Book.KLAYOUT",
            "a.ai",
            "b.eps",
            "c.idml",
        ] {
            assert_eq!(infer_format(path), "retired", "{path}");
            assert!(
                is_supported(path) && !is_text(path) && !is_native(path),
                "{path}"
            );
        }
    }

    #[test]
    fn classifies_workspace_files() {
        assert_eq!(infer_format("notes/Plan.MD"), "markdown");
        assert_eq!(infer_format("photo.JPEG"), "image");
        assert_eq!(infer_format("archive.zip"), "binary");
        assert_eq!(infer_format("art/Cover.PSD"), "photo");
        assert_eq!(infer_format("films/Trailer.kfilm"), "film");
        assert!(is_supported("films/Trailer.kfilm"));
        assert_eq!(infer_format("ui/Home.kmockup"), "mockup");
        assert!(is_supported("ui/Home.kmockup"));
        assert_eq!(infer_format("motion/Intro.kmotion"), "motion");
        assert!(is_supported("motion/Intro.kmotion"));
        assert_eq!(infer_format("songs/Theme.kmusic"), "music");
        assert!(is_supported("songs/Theme.kmusic"));
        assert_eq!(infer_format("plans/Floor.DXF"), "cad");
        assert!(is_supported("plans/Floor.dxf"));
        assert_eq!(infer_format("talks/Launch.kslide"), "slide");
        assert!(is_supported("talks/Launch.kslide"));
        assert_eq!(infer_format("data/Tasks.ktable"), "table");
        assert!(is_supported("data/Tasks.ktable"));
        assert!(!is_text("data/Tasks.ktable"));
        assert_eq!(infer_format("plans/Roadmap.kboard"), "board");
        assert!(is_supported("plans/Roadmap.kboard"));
        assert!(!is_text("plans/Roadmap.kboard"));
        assert!(!is_editable("plans/Roadmap.kboard"));
        assert_eq!(infer_format("models/Room.kscene"), "scene");
        assert!(is_supported("models/Room.KSCENE"));
        assert!(!is_text("models/Room.kscene"));
        assert_eq!(infer_format("art/Poster.kdesign"), "design");
        assert!(is_supported("art/Poster.KDESIGN"));
        assert!(!is_text("art/Poster.kdesign"));
        assert!(is_supported("art/poster.psb"));
        assert!(!is_text("art/poster.kphoto"));
        assert_eq!(infer_format(".md"), "binary");
        assert!(is_editable("a/b.md"));
        assert!(!is_editable("a/b.txt"));
        assert!(is_text("a/b.json"));
        assert!(!is_supported("a/b.kitable"));
        assert!(is_supported("song.m4a"));
        assert!(!is_supported("tool.exe"));
    }
}
