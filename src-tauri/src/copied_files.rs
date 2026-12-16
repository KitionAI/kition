//! Image files the person copied in the file manager, for a paste into a kit.
//!
//! On Linux the webview gives a page only the copied files' paths (as text), not the files, so a
//! kit would paste `/home/<user>/Pictures/a.png` as text. The shell reads the copied files from
//! the system clipboard instead and hands the page the images among them. Only files the
//! clipboard names are read, and only images.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

/// At most this many files per paste.
const MAX_FILES: usize = 20;
/// A larger file is left out (it would not be a picture anyone pastes into a document).
const MAX_BYTES: u64 = 50 * 1024 * 1024;

/// `{ files: [{ name, mime, bytes_base64 }] }`: the copied image files, empty when none.
pub fn read() -> Value {
    let files: Vec<Value> = copied_paths()
        .iter()
        .filter_map(|path| image_file(path))
        .take(MAX_FILES)
        .collect();
    json!({ "files": files })
}

/// The copied files: the clipboard's file list (`text/uri-list`), else a text whose every line is
/// the path or `file://` address of one (what a file manager offers as its plain text).
fn copied_paths() -> Vec<PathBuf> {
    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return Vec::new();
    };
    if let Ok(list) = clipboard.get().file_list()
        && !list.is_empty()
    {
        return list;
    }
    clipboard
        .get_text()
        .map(|text| paths_in_text(&text))
        .unwrap_or_default()
}

/// The paths a text lists, one per line; none unless every line is an absolute path or a
/// `file://` address.
pub(crate) fn paths_in_text(text: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let path = if line.starts_with("file://") {
            url::Url::parse(line)
                .ok()
                .and_then(|url| url.to_file_path().ok())
        } else {
            Some(PathBuf::from(line)).filter(|path| path.is_absolute())
        };
        match path {
            Some(path) => paths.push(path),
            None => return Vec::new(),
        }
    }
    paths
}

/// The image type of a file, by its extension; `None` for any other file.
pub(crate) fn image_mime(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => return None,
    })
}

fn image_file(path: &Path) -> Option<Value> {
    let mime = image_mime(path)?;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some(json!({ "name": name, "mime": mime, "bytes_base64": STANDARD.encode(bytes) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_file_managers_text_names_its_files() {
        assert_eq!(
            paths_in_text("/home/a/图片/菜单_002.png\n"),
            vec![PathBuf::from("/home/a/图片/菜单_002.png")]
        );
        assert_eq!(
            paths_in_text("file:///home/a/%E5%9B%BE%E7%89%87/b%20c.png\r\n/home/a/d.jpg"),
            vec![
                PathBuf::from("/home/a/图片/b c.png"),
                PathBuf::from("/home/a/d.jpg")
            ]
        );
    }

    #[test]
    fn other_text_names_no_file() {
        assert!(paths_in_text("hello").is_empty());
        assert!(paths_in_text("/home/a/b.png\nsee this").is_empty());
        assert!(paths_in_text("https://example.com/a.png").is_empty());
        assert!(paths_in_text("").is_empty());
    }

    #[test]
    fn only_images_are_read() {
        assert_eq!(image_mime(Path::new("/a/B.PNG")), Some("image/png"));
        assert_eq!(image_mime(Path::new("/a/b.jpeg")), Some("image/jpeg"));
        assert_eq!(image_mime(Path::new("/a/b.txt")), None);
        assert_eq!(image_mime(Path::new("/a/b")), None);
    }
}
