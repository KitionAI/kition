//! Sending a file by mail (Kition Desktop host action `mail.send`; docs/kits.md): the bytes a kit
//! hands over become an attachment of a new message in the person's own mail app, which they
//! address, write, and send themselves. Nothing is sent without them. macOS composes through the
//! system's sharing service (`NSSharingServiceNameComposeEmail`), Windows through Simple MAPI
//! (`MAPISendMailW` with its dialog), Linux through `xdg-email`.
//!
//! The attachment is written to a folder of its own under Kition's cache (`mail/<id>/<name>`),
//! which the mail app reads; folders older than a day are removed when the next one is made.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, State};

use crate::desktop::Desktop;

type CommandResult<T = Value> = Result<T, String>;

/// What the message starts with; the person may change all of it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Message {
    /// The attachment's file name.
    pub name: String,
    pub subject: String,
    pub to: Vec<String>,
}

const KEEP_ATTACHMENTS: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_RECIPIENTS: usize = 50;

/// A file name safe on every platform: the last segment, no control or reserved characters.
pub fn attachment_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();
    if cleaned.is_empty() {
        "Attachment".into()
    } else {
        cleaned.chars().take(120).collect()
    }
}

/// Addresses that look like addresses (`a@b`), without spaces or control characters.
pub fn recipients(to: &[String]) -> Vec<String> {
    to.iter()
        .map(|address| address.trim())
        .filter(|address| {
            address.len() <= 254
                && address
                    .split_once('@')
                    .is_some_and(|(user, host)| !user.is_empty() && host.contains('.'))
                && !address.chars().any(|c| {
                    c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';')
                })
        })
        .take(MAX_RECIPIENTS)
        .map(str::to_owned)
        .collect()
}

fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(300).collect()
}

/// Writes the attachment beside no other file, and removes attachments older than a day.
fn write_attachment(root: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .is_some_and(|age| age > KEEP_ATTACHMENTS);
            if old {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    let folder = root.join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(name);
    std::fs::write(&path, bytes)?;
    Ok(path)
}

#[cfg(target_os = "macos")]
async fn compose(app: &AppHandle, message: Message, attachment: PathBuf) -> CommandResult<bool> {
    use objc2::MainThreadMarker;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::{NSArray, NSString, NSURL};

    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let composed = (|| {
            MainThreadMarker::new().ok_or("mail must start on the main thread")?;
            let class =
                AnyClass::get(c"NSSharingService").ok_or("this Mac has no sharing services")?;
            // `NSSharingServiceNameComposeEmail`.
            let name = NSString::from_str("com.apple.share.Mail.compose");
            // SAFETY: `sharingServiceNamed:` is NSSharingService's documented class method.
            let service: Option<Retained<AnyObject>> =
                unsafe { msg_send![class, sharingServiceNamed: &*name] };
            let service = service.ok_or("this Mac has no mail app to compose with")?;
            let url = NSURL::fileURLWithPath(&NSString::from_str(&attachment.to_string_lossy()));
            let items = NSArray::from_retained_slice(&[url]);
            let to: Vec<Retained<NSString>> = message
                .to
                .iter()
                .map(|address| NSString::from_str(address))
                .collect();
            let to = NSArray::from_retained_slice(&to);
            let subject = NSString::from_str(&message.subject);
            // SAFETY: NSSharingService's documented methods, with an array of file URLs (items
            // that respond to NSPasteboardWriting) and an array of strings for the recipients.
            unsafe {
                let can: Bool = msg_send![&*service, canPerformWithItems: &*items];
                if !can.as_bool() {
                    return Err("the mail app cannot attach this file");
                }
                let _: () = msg_send![&*service, setSubject: &*subject];
                let _: () = msg_send![&*service, setRecipients: &*to];
                let _: () = msg_send![&*service, performWithItems: &*items];
            }
            Ok(())
        })();
        let _ = sender.send(composed.map_err(str::to_owned));
    })
    .map_err(|error| error.to_string())?;
    receiver
        .await
        .map_err(|_| "mail was cancelled".to_owned())??;
    Ok(true)
}

#[cfg(windows)]
async fn compose(_app: &AppHandle, message: Message, attachment: PathBuf) -> CommandResult<bool> {
    tauri::async_runtime::spawn_blocking(move || mapi::send(&message, &attachment))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(windows)]
mod mapi {
    use std::path::Path;

    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Mapi::{
        LPMAPISENDMAILW, MAPI_DIALOG, MAPI_LOGON_UI, MAPI_TO, MAPI_USER_ABORT, MapiFileDescW,
        MapiMessageW, MapiRecipDescW, SUCCESS_SUCCESS,
    };
    use windows::core::{PWSTR, s, w};

    use super::Message;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Opens the default mail client's compose dialog with the attachment (Simple MAPI); `false`
    /// when the person closed it without sending.
    pub fn send(message: &Message, attachment: &Path) -> Result<bool, String> {
        // SAFETY: loads the system's Simple MAPI stub and looks up its documented entry point.
        let send: LPMAPISENDMAILW = unsafe {
            let library = LoadLibraryW(w!("MAPI32.DLL"))
                .map_err(|_| "this computer has no mail client set up".to_owned())?;
            std::mem::transmute::<windows::Win32::Foundation::FARPROC, LPMAPISENDMAILW>(
                GetProcAddress(library, s!("MAPISendMailW")),
            )
        };
        let send =
            send.ok_or_else(|| "this computer's mail client cannot attach files".to_owned())?;
        let mut path = wide(&attachment.to_string_lossy());
        let mut name = wide(&message.name);
        let mut subject = wide(&message.subject);
        let mut addresses: Vec<Vec<u16>> = message
            .to
            .iter()
            .map(|address| wide(&format!("SMTP:{address}")))
            .collect();
        let mut recipients: Vec<MapiRecipDescW> = addresses
            .iter_mut()
            .map(|address| MapiRecipDescW {
                ulRecipClass: MAPI_TO,
                lpszName: PWSTR(address.as_mut_ptr()),
                lpszAddress: PWSTR(address.as_mut_ptr()),
                ..Default::default()
            })
            .collect();
        let mut file = MapiFileDescW {
            nPosition: u32::MAX,
            lpszPathName: PWSTR(path.as_mut_ptr()),
            lpszFileName: PWSTR(name.as_mut_ptr()),
            ..Default::default()
        };
        let mapi_message = MapiMessageW {
            lpszSubject: PWSTR(subject.as_mut_ptr()),
            nRecipCount: recipients.len() as u32,
            lpRecips: if recipients.is_empty() {
                std::ptr::null_mut()
            } else {
                recipients.as_mut_ptr()
            },
            nFileCount: 1,
            lpFiles: &mut file,
            ..Default::default()
        };
        // SAFETY: every string and array outlives the call, which shows the client's dialog.
        let answer = unsafe { send(0, 0, &mapi_message, MAPI_DIALOG | MAPI_LOGON_UI, 0) };
        match answer {
            SUCCESS_SUCCESS => Ok(true),
            MAPI_USER_ABORT => Ok(false),
            code => Err(format!("the mail client did not open (MAPI error {code})")),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
async fn compose(_app: &AppHandle, message: Message, attachment: PathBuf) -> CommandResult<bool> {
    let mut command = tokio::process::Command::new("xdg-email");
    if !message.subject.is_empty() {
        command.args(["--subject", &message.subject]);
    }
    command.arg("--attach").arg(&attachment);
    command.args(&message.to);
    let status = command
        .status()
        .await
        .map_err(|_| "this computer has no xdg-email to open a mail app with".to_owned())?;
    if !status.success() {
        return Err("the mail app did not open".into());
    }
    Ok(true)
}

/// `SendMail`: opens a new message in the person's mail app with the bytes (the raw body) attached,
/// as `kition-mail` (JSON, percent-encoded: `name`, `subject`, `to`) says. Answers whether the
/// message opened (Windows: whether it was sent from the dialog).
#[tauri::command]
pub async fn send_mail(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: tauri::ipc::Request<'_>,
) -> CommandResult {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("send_mail takes the attachment as raw bytes".into());
    };
    let header = request
        .headers()
        .get("kition-mail")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let decoded = percent_encoding::percent_decode_str(header).decode_utf8_lossy();
    let asked: Message =
        serde_json::from_str(&decoded).map_err(|_| "the message is malformed".to_owned())?;
    let message = Message {
        name: attachment_name(&asked.name),
        subject: plain(&asked.subject),
        to: recipients(&asked.to),
    };
    let root = state.env().cache_dir.join("mail");
    let name = message.name.clone();
    let bytes = bytes.clone();
    let attachment =
        tauri::async_runtime::spawn_blocking(move || write_attachment(&root, &name, &bytes))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|_| "the attachment could not be written".to_owned())?;
    let opened = compose(&app, message, attachment).await?;
    Ok(json!({ "opened": opened }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_addresses_are_cleaned() {
        assert_eq!(attachment_name("../../Q3 report.pdf"), "Q3 report.pdf");
        assert_eq!(attachment_name(".hidden"), "hidden");
        assert_eq!(attachment_name("a<b>:c\u{7}.pdf"), "abc.pdf");
        assert_eq!(attachment_name(""), "Attachment");
        let to = [
            "alice@example.com",
            "bob",
            "eve@example.com, mallory@example.com",
            " carol@example.org ",
        ]
        .map(String::from);
        assert_eq!(recipients(&to), ["alice@example.com", "carol@example.org"]);
    }

    #[test]
    fn attachments_get_a_folder_of_their_own() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let first = write_attachment(root.path(), "a.pdf", b"%PDF")?;
        let second = write_attachment(root.path(), "a.pdf", b"%PDF")?;
        assert_ne!(first.parent(), second.parent());
        assert_eq!(std::fs::read(&first)?, b"%PDF");
        Ok(())
    }
}
