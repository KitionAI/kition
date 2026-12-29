//! Bringing Kition to the front when a browser sign-in completes, and keeping the `kition://`
//! scheme Kition's. The sign-in callback is served by this app (the runtime on loopback), so the
//! app raises its own window rather than relying on the page opening `kition://`, which another
//! app (a development build, say) may have claimed.

use tauri::{AppHandle, Manager, Runtime};

use crate::windows::Windows;

/// A runtime's sign-in callback raises its window through this.
pub struct WindowFocus<R: Runtime>(pub AppHandle<R>);

impl<R: Runtime> kition_desktop::AppFocus for WindowFocus<R> {
    fn bring_to_front(&self, window: &str) {
        let (app, window) = (self.0.clone(), window.to_owned());
        let _ = self
            .0
            .run_on_main_thread(move || bring_to_front(&app, &window));
    }
}

/// Brings the window `label` in front of every other app, or Kition's front one when it is closed by
/// now. Runs on the main thread.
pub fn bring_to_front<R: Runtime>(app: &AppHandle<R>, label: &str) {
    #[cfg(target_os = "macos")]
    activate_app();
    let windows = app.state::<Windows>();
    let Some(desktop) = windows.of(label).or_else(|| windows.front()) else {
        return;
    };
    if let Err(error) = crate::window::show(app, &desktop) {
        eprintln!("failed to show the window: {error}");
    }
}

/// Makes Kition the active application, so its window comes in front of the browser.
#[cfg(target_os = "macos")]
pub fn activate_app() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    if let Some(mtm) = MainThreadMarker::new() {
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
}

/// Whether Kition should take the `kition` scheme: when no app handles it, or another one does.
#[cfg(any(target_os = "macos", test))]
pub fn should_claim_scheme(current: Option<&str>, ours: &str) -> bool {
    current.is_none_or(|handler| !handler.eq_ignore_ascii_case(ours))
}

/// In a release build on macOS, makes this app (`identifier`, its bundle id) the default handler
/// of `kition://` when another app holds it. Development builds leave the system's choice alone.
#[cfg(target_os = "macos")]
pub fn claim_url_scheme(identifier: &str) {
    use std::ffi::c_void;

    use objc2_foundation::NSString;

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSCopyDefaultHandlerForURLScheme(scheme: *const c_void) -> *const c_void;
        fn LSSetDefaultHandlerForURLScheme(scheme: *const c_void, handler: *const c_void) -> i32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(value: *const c_void);
    }

    if cfg!(debug_assertions) {
        return;
    }
    let scheme = NSString::from_str("kition");
    let scheme_ref = objc2::rc::Retained::as_ptr(&scheme).cast::<c_void>();
    // SAFETY: NSString is toll-free bridged to CFString; the copied handler is ours to release.
    let current = unsafe {
        let handler = LSCopyDefaultHandlerForURLScheme(scheme_ref);
        if handler.is_null() {
            None
        } else {
            let text = (*handler.cast::<NSString>()).to_string();
            CFRelease(handler);
            Some(text)
        }
    };
    if !should_claim_scheme(current.as_deref(), identifier) {
        return;
    }
    let ours = NSString::from_str(identifier);
    // SAFETY: both arguments are live CFStrings (bridged NSStrings) for the call's duration.
    let status = unsafe {
        LSSetDefaultHandlerForURLScheme(scheme_ref, objc2::rc::Retained::as_ptr(&ours).cast())
    };
    if status != 0 {
        eprintln!("could not make Kition the kition:// handler (OSStatus {status})");
    }
}

#[cfg(test)]
mod tests {
    use super::should_claim_scheme;

    #[test]
    fn claims_the_scheme_only_from_another_app() {
        assert!(should_claim_scheme(None, "com.kition.desktop"));
        assert!(should_claim_scheme(
            Some("com.github.Electron"),
            "com.kition.desktop"
        ));
        assert!(!should_claim_scheme(
            Some("com.kition.desktop"),
            "com.kition.desktop"
        ));
        assert!(!should_claim_scheme(
            Some("COM.Kition.Desktop"),
            "com.kition.desktop"
        ));
    }
}
