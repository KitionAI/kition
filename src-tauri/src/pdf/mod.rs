//! Printing a PDF a kit hands over, with the system's dialog or on a printer the kit's own dialog
//! chose.

#[cfg(windows)]
use tauri::Manager;
use tauri::Runtime;
use tokio::sync::oneshot;

#[cfg(target_os = "linux")]
mod dialog_linux;
#[cfg(target_os = "macos")]
mod dialog_macos;
#[cfg(windows)]
mod dialog_windows;

/// Prints the PDF `bytes` a kit hands over (KitFiles `files/print`) with the
/// system's print dialog over `window`; answers whether the person printed.
/// Each platform prints the PDF its own way: macOS with PDFKit, Linux by
/// sending the file through GTK's print dialog, Windows by rendering its pages
/// with Windows.Data.Pdf into the printer `PrintDlgEx` chose. The dialog stays
/// open as long as the person wants it: no timeout.
#[cfg(target_os = "macos")]
pub async fn print_with_dialog<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    bytes: Vec<u8>,
    title: String,
) -> Result<bool, String> {
    let (done_sender, done) = oneshot::channel();
    window
        .with_webview(move |webview| dialog_macos::print(&webview, &bytes, &title, done_sender))
        .map_err(|error| error.to_string())?;
    done.await
        .map_err(|_| "printing was cancelled".to_owned())?
}

#[cfg(target_os = "linux")]
pub async fn print_with_dialog<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    bytes: Vec<u8>,
    title: String,
) -> Result<bool, String> {
    use gtk::prelude::*;

    let (done_sender, done) = oneshot::channel();
    window
        .with_webview(move |webview| {
            let parent = webview
                .inner()
                .toplevel()
                .and_then(|widget| widget.downcast::<gtk::Window>().ok());
            dialog_linux::print(parent, &bytes, &title, done_sender);
        })
        .map_err(|error| error.to_string())?;
    done.await
        .map_err(|_| "printing was cancelled".to_owned())?
}

#[cfg(windows)]
pub async fn print_with_dialog<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    bytes: Vec<u8>,
    title: String,
) -> Result<bool, String> {
    let bytes = std::sync::Arc::new(bytes);
    let counted = bytes.clone();
    let pages = tokio::task::spawn_blocking(move || dialog_windows::page_count(&counted))
        .await
        .map_err(|error| error.to_string())??;
    let owner = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    let (chosen_sender, chosen) = oneshot::channel();
    window
        .app_handle()
        .run_on_main_thread(move || {
            let _ = chosen_sender.send(dialog_windows::ask(owner, pages));
        })
        .map_err(|error| error.to_string())?;
    let Some(choice) = chosen
        .await
        .map_err(|_| "printing was cancelled".to_owned())??
    else {
        return Ok(false);
    };
    tokio::task::spawn_blocking(move || dialog_windows::print(choice, &bytes, &title))
        .await
        .map_err(|error| error.to_string())??;
    Ok(true)
}

/// What a kit's own print dialog chose for a Windows printer (`print.submit`): the printer's name,
/// a `DMPAPER_*` paper, the orientation, `none`/`long-edge`/`short-edge`, grayscale, copies, and
/// 1-based page ranges.
#[cfg(windows)]
pub struct PrinterSettings {
    pub printer: String,
    pub paper: Option<i16>,
    pub landscape: Option<bool>,
    pub duplex: Option<String>,
    pub grayscale: bool,
    pub copies: u32,
    pub pages: Option<Vec<(u32, u32)>>,
}

/// Prints a PDF on a Windows printer with `settings`, without the dialog (a worker thread).
#[cfg(windows)]
pub async fn print_on_printer(
    bytes: Vec<u8>,
    title: String,
    settings: PrinterSettings,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let pages = dialog_windows::page_count(&bytes)?;
        let choice = dialog_windows::printer_choice(&settings, pages)?;
        dialog_windows::print(choice, &bytes, &title)
    })
    .await
    .map_err(|error| error.to_string())?
}
