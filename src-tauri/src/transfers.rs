//! Large bytes between the page and the shell. A request is JSON, where bytes are base64 text: a
//! third larger, built and read on the page's own thread, and refused by the page's engine once the
//! text passes its longest string (about 384 MB of bytes in Chromium). So bytes over [`INLINE_MAX`]
//! travel beside the request, raw: the page sends them in pieces to a file kept here
//! (`begin_upload`, `write_upload`) and names its token in the request (`upload`); an answer names
//! the token of bytes held here, which the page takes once (`take_download`).

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Map, Value};
use tempfile::NamedTempFile;

use crate::desktop::blocking;
use crate::request::Request;
use crate::windows::Here;
use crate::workspace::safety::invalid;

type CommandResult<T = Value> = Result<T, String>;

/// Bytes up to this many stay in the JSON, as base64 (the page's `INLINE_BYTES`).
pub const INLINE_MAX: usize = 256 << 10;
/// A page that went away before it took its bytes: they are let go this long after.
const KEPT: Duration = Duration::from_secs(120);

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type Upload = Arc<Mutex<NamedTempFile>>;
/// The files being received, by token, each with the window whose page sends it.
type Uploads = HashMap<String, (String, Upload)>;

/// Dropped (and deleted) with their window, or with the app.
fn uploads() -> &'static Mutex<Uploads> {
    static UPLOADS: OnceLock<Mutex<Uploads>> = OnceLock::new();
    UPLOADS.get_or_init(Mutex::default)
}

/// Bytes an answer named, by token, and since when.
type Downloads = HashMap<String, (Instant, Vec<u8>)>;

fn downloads() -> &'static Mutex<Downloads> {
    static DOWNLOADS: OnceLock<Mutex<Downloads>> = OnceLock::new();
    DOWNLOADS.get_or_init(Mutex::default)
}

fn begin(window: &str) -> io::Result<String> {
    let token = uuid::Uuid::new_v4().to_string();
    let file = NamedTempFile::with_prefix("kition-upload-")?;
    let upload = Arc::new(Mutex::new(file));
    held(uploads()).insert(token.clone(), (window.to_owned(), upload));
    Ok(token)
}

/// The page of `window` is gone: no request takes what it was sending.
pub fn forget_window(window: &str) {
    held(uploads()).retain(|_, (sender, _)| sender != window);
}

fn append(token: &str, bytes: &[u8]) -> io::Result<()> {
    let upload = held(uploads())
        .get(token)
        .map(|(_, upload)| Arc::clone(upload))
        .ok_or_else(|| invalid("no such upload"))?;
    held(&upload).write_all(bytes)
}

/// A received file; it is deleted when this is dropped.
pub struct Received(Upload);

impl Received {
    pub fn path(&self) -> PathBuf {
        held(&self.0).path().to_owned()
    }

    fn read(&self) -> io::Result<Vec<u8>> {
        read_whole(&self.path())
    }
}

fn read_whole(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let size = usize::try_from(file.metadata()?.len()).unwrap_or_default();
    let mut bytes = Vec::with_capacity(size);
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The upload a request names: its token works once.
pub fn take_upload(token: &str) -> io::Result<Received> {
    held(uploads())
        .remove(token)
        .map(|(_, upload)| Received(upload))
        .ok_or_else(|| invalid("no such upload"))
}

/// The bytes a request carries as `name`: `<name>_base64`, or the upload `<name>_upload` names.
pub fn bytes_of(request: &Request, name: &str) -> io::Result<Option<Vec<u8>>> {
    if let Some(token) = request.string(&format!("{name}_upload")) {
        return take_upload(&token)?.read().map(Some);
    }
    match request
        .value(&format!("{name}_base64"))
        .filter(|value| !value.is_null())
    {
        None => Ok(None),
        Some(value) => BASE64
            .decode(value.as_str().unwrap_or_default().trim())
            .map(Some)
            .map_err(|_| invalid(format!("{name} is not base64"))),
    }
}

/// Puts `bytes` in an answer as `<name>_base64`, or holds them and names their token as
/// `<name>_download`.
pub fn put_bytes(answer: &mut Map<String, Value>, name: &str, bytes: Vec<u8>) {
    if bytes.len() <= INLINE_MAX {
        answer.insert(format!("{name}_base64"), BASE64.encode(&bytes).into());
        return;
    }
    let token = uuid::Uuid::new_v4().to_string();
    let mut kept = held(downloads());
    kept.retain(|_, (since, _)| since.elapsed() < KEPT);
    kept.insert(token.clone(), (Instant::now(), bytes));
    answer.insert(format!("{name}_download"), token.into());
}

fn take(token: &str) -> Option<Vec<u8>> {
    held(downloads()).remove(token).map(|(_, bytes)| bytes)
}

/// `BeginUpload`: an empty file to send bytes to; its token.
#[tauri::command]
pub async fn begin_upload(here: Here) -> CommandResult<String> {
    blocking(move || begin(&here.label)).await
}

/// `WriteUpload`: the next piece of an upload, as the raw body; its token in a header.
#[tauri::command]
pub async fn write_upload(request: tauri::ipc::Request<'_>) -> CommandResult<()> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("write_upload takes the piece as raw bytes".into());
    };
    let token = request
        .headers()
        .get("kition-upload")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let bytes = bytes.clone();
    blocking(move || append(&token, &bytes)).await
}

/// `ForgetUpload`: drops an upload no request took.
#[tauri::command]
pub fn forget_upload(token: String) {
    held(uploads()).remove(&token);
}

/// `TakeDownload`: the bytes an answer named, once.
#[tauri::command]
pub async fn take_download(token: String) -> CommandResult<tauri::ipc::Response> {
    take(&token)
        .map(tauri::ipc::Response::new)
        .ok_or_else(|| "no such download".to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// An upload of `bytes`, sent in two pieces, as the page sends one.
    pub(crate) fn uploaded(bytes: &[u8]) -> String {
        uploaded_in("main", bytes)
    }

    /// The same by the page of `window`.
    pub(crate) fn uploaded_in(window: &str, bytes: &[u8]) -> String {
        let token = begin(window).unwrap_or_else(|err| panic!("{err}"));
        let (first, second) = bytes.split_at(bytes.len() / 2);
        for piece in [first, second] {
            append(&token, piece).unwrap_or_else(|err| panic!("{err}"));
        }
        token
    }

    /// What `take_download` answers.
    pub(crate) fn downloaded(token: &Value) -> Vec<u8> {
        take(token.as_str().unwrap_or_default()).unwrap_or_else(|| panic!("no such download"))
    }

    fn request(value: Value) -> Request {
        Request::new(Some(value))
    }

    #[test]
    fn an_upload_is_taken_once_and_its_file_goes() {
        let token = uploaded(b"a large file");
        let received = take_upload(&token).unwrap_or_else(|err| panic!("{err}"));
        let path = received.path();
        assert_eq!(
            std::fs::read(&path).unwrap_or_else(|err| panic!("{err}")),
            b"a large file"
        );
        assert!(take_upload(&token).is_err());
        assert!(append(&token, b"more").is_err());
        drop(received);
        assert!(!path.exists());
        let forgotten = uploaded(b"left");
        forget_upload(forgotten.clone());
        assert!(take_upload(&forgotten).is_err());
    }

    #[test]
    fn a_requests_bytes_come_inline_or_from_an_upload() {
        let token = uploaded(&[1, 2, 3]);
        let read =
            |value: Value| bytes_of(&request(value), "blobs").unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(read(json!({ "blobs_upload": token })), Some(vec![1, 2, 3]));
        assert_eq!(read(json!({ "blobs_base64": "AQID" })), Some(vec![1, 2, 3]));
        assert_eq!(read(json!({ "blobs_base64": null })), None);
        assert!(bytes_of(&request(json!({ "blobs_base64": "%" })), "blobs").is_err());
        assert!(bytes_of(&request(json!({ "blobs_upload": "gone" })), "blobs").is_err());
    }

    #[test]
    fn an_answers_large_bytes_are_taken_beside_it() {
        let mut answer = Map::new();
        put_bytes(&mut answer, "snapshot", vec![7; INLINE_MAX]);
        put_bytes(&mut answer, "blobs", vec![8; INLINE_MAX + 1]);
        assert!(answer.contains_key("snapshot_base64") && !answer.contains_key("blobs_base64"));
        let token = answer["blobs_download"].clone();
        assert_eq!(downloaded(&token), vec![8; INLINE_MAX + 1]);
        assert!(take(token.as_str().unwrap_or_default()).is_none());
    }
}
