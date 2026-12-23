//! What the app answers when a page asks its web view for a device: only the microphone, for a kit
//! that records (`docs/kits.md`, "The microphone").
//!
//! The main window needs an answer on Linux only. macOS asks the person itself, with the sentence in
//! `Info.plist`, and WebView2 on Windows shows its own prompt.

use tauri::webview::{PermissionKind, PermissionResponse};

/// The main window on Linux. WebKitGTK has no prompt and refuses what the app leaves open, so the
/// app allows the microphone. The request does not say which page asks; only Kition's own page and
/// the kit frames in it can (`allow` in `KitFrame.tsx`). Everything else keeps WebKitGTK's answer,
/// and with it a request for the camera and the microphone together.
#[cfg(any(target_os = "linux", test))]
pub fn linux_main_window(kind: PermissionKind) -> PermissionResponse {
    match kind {
        PermissionKind::Microphone => PermissionResponse::Allow,
        _ => PermissionResponse::Default,
    }
}

/// The hidden window a PDF export prints from. It runs a document's own HTML where nobody sees it,
/// so it never records. Without an answer here wry allows it on macOS, and the system asks only
/// once for the whole app.
pub fn print_window(kind: PermissionKind) -> PermissionResponse {
    match kind {
        PermissionKind::Microphone => PermissionResponse::Deny,
        _ => PermissionResponse::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every other device or feature a page can ask for.
    const OTHERS: [PermissionKind; 15] = [
        PermissionKind::Camera,
        PermissionKind::Geolocation,
        PermissionKind::Notifications,
        PermissionKind::ClipboardRead,
        PermissionKind::DisplayCapture,
        PermissionKind::Midi,
        PermissionKind::Sensors,
        PermissionKind::MediaKeySystemAccess,
        PermissionKind::LocalFonts,
        PermissionKind::WindowManagement,
        PermissionKind::PointerLock,
        PermissionKind::AutomaticDownloads,
        PermissionKind::FileSystemAccess,
        PermissionKind::Autoplay,
        PermissionKind::Other,
    ];

    #[test]
    fn allows_only_the_microphone_in_the_main_window_on_linux() {
        assert_eq!(
            linux_main_window(PermissionKind::Microphone),
            PermissionResponse::Allow
        );
        for kind in OTHERS {
            assert_eq!(
                linux_main_window(kind),
                PermissionResponse::Default,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn never_records_in_the_print_window() {
        assert_eq!(
            print_window(PermissionKind::Microphone),
            PermissionResponse::Deny
        );
        for kind in OTHERS {
            assert_eq!(print_window(kind), PermissionResponse::Default, "{kind:?}");
        }
    }
}
