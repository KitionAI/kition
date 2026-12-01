//! Pages from a scanner (Kition Desktop host actions `scan.scanners` and `scan.acquire`;
//! docs/kits.md), handed to the kit as images it inserts as pages. macOS scans through Image
//! Capture (ImageCaptureCore: the scanners the system sees, local and on the network), Windows
//! through WIA's own scan dialog, Linux through SANE (`scanimage`). The scanned files are written
//! to a folder of their own under Kition's cache, read back, and removed.

use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, State};

use crate::desktop::Desktop;

type CommandResult<T = Value> = Result<T, String>;

/// A scanner: its id, its name, and its paper sources when the system says before a scan.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scanner {
    pub id: String,
    pub name: String,
    pub sources: Vec<String>,
}

/// What the kit asks for: a scanner (the first one without), `flatbed` or `feeder`, `color`,
/// `gray`, or `bw`, and dots per inch.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScanSettings {
    pub scanner: Option<String>,
    pub source: Option<String>,
    pub color: Option<String>,
    pub resolution: Option<u32>,
}

const MAX_PAGES: usize = 200;
#[cfg(target_os = "macos")]
const SCAN_TIMEOUT: Duration = Duration::from_secs(15 * 60);
#[cfg(target_os = "macos")]
const BROWSE_TIME: Duration = Duration::from_secs(3);

/// The settings as the kit may give them: known values only, 50 to 1200 dpi (300 without).
pub fn checked(settings: ScanSettings) -> ScanSettings {
    ScanSettings {
        scanner: settings
            .scanner
            .filter(|id| !id.is_empty() && id.len() <= 200 && !id.chars().any(char::is_control)),
        source: settings
            .source
            .filter(|source| source == "flatbed" || source == "feeder"),
        color: settings
            .color
            .filter(|color| matches!(color.as_str(), "color" | "gray" | "bw")),
        resolution: Some(
            settings
                .resolution
                .filter(|dpi| (50..=1200).contains(dpi))
                .unwrap_or(300),
        ),
    }
}

/// The scanned images in `folder`, oldest first, as `{ name, mime, base64 }`.
pub fn read_images(folder: &Path) -> Vec<Value> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|(_, path)| {
            let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "tif" | "tiff" => "image/tiff",
                "pnm" => "image/x-portable-anymap",
                _ => return None,
            };
            let bytes = std::fs::read(&path).ok()?;
            Some((mime, bytes))
        })
        .take(MAX_PAGES)
        .enumerate()
        .map(|(index, (mime, bytes))| {
            let extension = mime.rsplit('/').next().unwrap_or("png").replace("x-portable-anymap", "pnm");
            json!({ "name": format!("Scan {}.{extension}", index + 1), "mime": mime, "base64": BASE64.encode(bytes) })
        })
        .collect()
}

fn scan_folder(state: &Desktop) -> std::io::Result<PathBuf> {
    let folder = state
        .env()
        .cache_dir
        .join("scans")
        .join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

#[cfg(target_os = "macos")]
mod ica {
    //! Image Capture: a device browser finds the scanners; a scan opens the chosen one's
    //! session, selects its functional unit (flatbed or feeder), sets the colour and resolution,
    //! and scans to files in the folder it is given. Everything runs on the main thread, where
    //! Image Capture calls its delegates; the command waits for the delegate's answer.

    use std::cell::RefCell;
    use std::path::PathBuf;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject, NSObjectProtocol};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_foundation::{NSRect, NSSize, NSString, NSURL};
    use tokio::sync::oneshot;

    use super::{ScanSettings, Scanner};

    #[link(name = "ImageCaptureCore", kind = "framework")]
    unsafe extern "C" {}

    /// `ICDeviceTypeMaskScanner` and every `ICDeviceLocationTypeMask`.
    const SCANNERS_ANYWHERE: usize = 0x0000_0002 | 0x0000_FF00;
    const FLATBED: usize = 0;
    const FEEDER: usize = 3;

    pub type Answer = oneshot::Sender<Result<Outcome, String>>;

    pub enum Outcome {
        Scanners(Vec<Scanner>),
        Scanned,
    }

    #[derive(Default)]
    struct Job {
        /// `None` lists the scanners; `Some` scans with these settings into the folder.
        scan: Option<(ScanSettings, PathBuf)>,
        browser: Option<Retained<AnyObject>>,
        found: Vec<Retained<AnyObject>>,
        device: Option<Retained<AnyObject>>,
        unit_asked: bool,
        answer: Option<Answer>,
    }

    struct Ivars {
        job: RefCell<Job>,
    }

    fn text(value: Option<Retained<NSString>>) -> String {
        value.map(|text| text.to_string()).unwrap_or_default()
    }

    fn describe(device: &AnyObject) -> Scanner {
        // SAFETY: ICDevice's documented `name` and `UUIDString` properties.
        let (name, id): (Option<Retained<NSString>>, Option<Retained<NSString>>) =
            unsafe { (msg_send![device, name], msg_send![device, UUIDString]) };
        Scanner {
            id: text(id),
            name: text(name),
            sources: Vec::new(),
        }
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "KitionScanDelegate"]
        #[ivars = Ivars]
        struct ScanDelegate;

        unsafe impl NSObjectProtocol for ScanDelegate {}

        impl ScanDelegate {
            #[unsafe(method(deviceBrowser:didAddDevice:moreComing:))]
            fn did_add(&self, _browser: *mut AnyObject, device: *mut AnyObject, _more: Bool) {
                // SAFETY: Image Capture hands a live device; it is retained here.
                let Some(device) = (unsafe { Retained::retain(device) }) else { return };
                let wanted = {
                    let mut job = self.ivars().job.borrow_mut();
                    job.found.push(device.clone());
                    match &job.scan {
                        Some((settings, _)) if job.device.is_none() => settings
                            .scanner
                            .as_ref()
                            .is_none_or(|id| *id == describe(&device).id),
                        _ => false,
                    }
                };
                if wanted {
                    self.open(device);
                }
            }

            #[unsafe(method(deviceBrowser:didRemoveDevice:moreGoing:))]
            fn did_remove_from_browser(&self, _browser: *mut AnyObject, _device: *mut AnyObject, _more: Bool) {}

            #[unsafe(method(didRemoveDevice:))]
            fn did_remove(&self, device: *mut AnyObject) {
                let ours = self
                    .ivars()
                    .job
                    .borrow()
                    .device
                    .as_ref()
                    .is_some_and(|open| std::ptr::eq(Retained::as_ptr(open), device.cast_const()));
                if ours {
                    self.finish(Err("the scanner went away".into()));
                }
            }

            #[unsafe(method(device:didOpenSessionWithError:))]
            fn did_open(&self, _device: *mut AnyObject, error: *mut AnyObject) {
                if !error.is_null() {
                    self.finish(Err("the scanner did not open".into()));
                    return;
                }
                let job = self.ivars().job.borrow();
                let (Some(device), Some((settings, _))) = (job.device.clone(), job.scan.as_ref()) else { return };
                let unit = if settings.source.as_deref() == Some("feeder") { FEEDER } else { FLATBED };
                drop(job);
                self.ivars().job.borrow_mut().unit_asked = true;
                // SAFETY: ICScannerDevice's documented request; the delegate hears the answer.
                unsafe {
                    let _: () = msg_send![&*device, requestSelectFunctionalUnit: unit];
                }
            }

            #[unsafe(method(device:didCloseSessionWithError:))]
            fn did_close(&self, _device: *mut AnyObject, _error: *mut AnyObject) {}

            #[unsafe(method(scannerDevice:didSelectFunctionalUnit:error:))]
            fn did_select(&self, scanner: *mut AnyObject, unit: *mut AnyObject, error: *mut AnyObject) {
                let asked = self.ivars().job.borrow().unit_asked;
                if !asked || scanner.is_null() || unit.is_null() {
                    return;
                }
                if !error.is_null() {
                    self.finish(Err("the scanner has no such paper source".into()));
                    return;
                }
                self.ivars().job.borrow_mut().unit_asked = false;
                let Some((settings, folder)) = self.ivars().job.borrow().scan.clone() else { return };
                // SAFETY: the functional unit's and scanner's documented properties, set before
                // the scan; the scan area is the whole bed in the unit's own measurement.
                unsafe {
                    let unit = &*unit;
                    let scanner = &*scanner;
                    let (pixels, depth): (usize, usize) = match settings.color.as_deref() {
                        Some("bw") => (0, 1),
                        Some("gray") => (1, 8),
                        _ => (2, 8),
                    };
                    let _: () = msg_send![unit, setPixelDataType: pixels];
                    let _: () = msg_send![unit, setBitDepth: depth];
                    let dpi = settings.resolution.unwrap_or(300) as usize;
                    let supported: Option<Retained<AnyObject>> = msg_send![unit, supportedResolutions];
                    let fits = supported.is_some_and(|set| {
                        let contains: Bool = msg_send![&*set, containsIndex: dpi];
                        contains.as_bool()
                    });
                    if fits {
                        let _: () = msg_send![unit, setResolution: dpi];
                    }
                    let kind: usize = msg_send![unit, type];
                    if kind == FLATBED {
                        let size: NSSize = msg_send![unit, physicalSize];
                        let _: () = msg_send![unit, setScanArea: NSRect::new(objc2_foundation::NSPoint::new(0.0, 0.0), size)];
                    }
                    let _: () = msg_send![scanner, setTransferMode: 0usize];
                    let directory = NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()));
                    let _: () = msg_send![scanner, setDownloadsDirectory: &*directory];
                    let _: () = msg_send![scanner, setDocumentName: &*NSString::from_str("Scan")];
                    let _: () = msg_send![scanner, setDocumentUTI: &*NSString::from_str("public.png")];
                    let _: () = msg_send![scanner, requestScan];
                }
            }

            #[unsafe(method(scannerDevice:didScanToURL:))]
            fn did_scan(&self, _scanner: *mut AnyObject, _url: *mut AnyObject) {}

            #[unsafe(method(scannerDevice:didCompleteScanWithError:))]
            fn did_complete(&self, scanner: *mut AnyObject, error: *mut AnyObject) {
                if !scanner.is_null() {
                    // SAFETY: the session this delegate opened.
                    unsafe {
                        let _: () = msg_send![&*scanner, requestCloseSession];
                    }
                }
                self.finish(if error.is_null() { Ok(Outcome::Scanned) } else { Err("the scan did not finish".into()) });
            }
        }
    );

    impl ScanDelegate {
        fn new(
            mtm: MainThreadMarker,
            scan: Option<(ScanSettings, PathBuf)>,
            answer: Answer,
        ) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Ivars {
                job: RefCell::new(Job {
                    scan,
                    answer: Some(answer),
                    ..Job::default()
                }),
            });
            // SAFETY: NSObject's designated initializer.
            unsafe { msg_send![super(this), init] }
        }

        fn open(&self, device: Retained<AnyObject>) {
            {
                let mut job = self.ivars().job.borrow_mut();
                job.device = Some(device.clone());
                if let Some(browser) = job.browser.as_ref() {
                    // SAFETY: ICDeviceBrowser's documented `stop`.
                    unsafe {
                        let _: () = msg_send![&**browser, stop];
                    }
                }
            }
            // SAFETY: ICDevice's documented delegate and session request; the delegate is kept
            // alive by the jobs table until it answers.
            unsafe {
                let _: () = msg_send![&*device, setDelegate: self];
                let _: () = msg_send![&*device, requestOpenSession];
            }
        }

        /// The scanners found so far (a listing's answer).
        pub fn list(&self) {
            let scanners = self
                .ivars()
                .job
                .borrow()
                .found
                .iter()
                .map(|device| describe(device))
                .collect();
            self.finish(Ok(Outcome::Scanners(scanners)));
        }

        pub fn finish(&self, outcome: Result<Outcome, String>) {
            let mut job = self.ivars().job.borrow_mut();
            if let Some(browser) = job.browser.take() {
                // SAFETY: ICDeviceBrowser's documented `stop`.
                unsafe {
                    let _: () = msg_send![&*browser, stop];
                }
            }
            if let Some(answer) = job.answer.take() {
                let _ = answer.send(outcome);
            }
        }
    }

    thread_local! {
        /// The jobs running on the main thread, by id: their delegates live until they answer.
        static JOBS: RefCell<std::collections::HashMap<u64, Retained<ScanDelegate>>> = RefCell::default();
    }

    /// Starts a job on the main thread: browses for scanners, and scans when `scan` says.
    pub fn start(id: u64, scan: Option<(ScanSettings, PathBuf)>, answer: Answer) {
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = answer.send(Err("scanning must start on the main thread".into()));
            return;
        };
        let Some(class) = AnyClass::get(c"ICDeviceBrowser") else {
            let _ = answer.send(Err("this Mac has no Image Capture".into()));
            return;
        };
        let delegate = ScanDelegate::new(mtm, scan, answer);
        // SAFETY: ICDeviceBrowser's documented initializer, delegate, mask, and `start`.
        let browser: Retained<AnyObject> = unsafe {
            let browser: Retained<AnyObject> = msg_send![msg_send![class, alloc], init];
            let _: () = msg_send![&*browser, setDelegate: &*delegate];
            let _: () = msg_send![&*browser, setBrowsedDeviceTypeMask: SCANNERS_ANYWHERE];
            let _: () = msg_send![&*browser, start];
            browser
        };
        delegate.ivars().job.borrow_mut().browser = Some(browser);
        JOBS.with(|jobs| jobs.borrow_mut().insert(id, delegate));
    }

    /// Ends a listing with what it found (on the main thread).
    pub fn list(id: u64) {
        if let Some(delegate) = JOBS.with(|jobs| jobs.borrow_mut().remove(&id)) {
            delegate.list();
        }
    }

    /// Ends a scan that has not answered: no scanner, or it took too long (on the main thread).
    pub fn give_up(id: u64, why: &str) {
        if let Some(delegate) = JOBS.with(|jobs| jobs.borrow_mut().remove(&id)) {
            delegate.finish(Err(why.to_owned()));
        }
    }

    /// Ends a scan that found no scanner to open (on the main thread).
    pub fn give_up_unless_open(id: u64) {
        let idle = JOBS.with(|jobs| {
            jobs.borrow()
                .get(&id)
                .is_some_and(|delegate| delegate.ivars().job.borrow().device.is_none())
        });
        if idle {
            give_up(id, "no scanner is connected");
        }
    }

    /// Forgets a job that answered (on the main thread).
    pub fn forget(id: u64) {
        JOBS.with(|jobs| jobs.borrow_mut().remove(&id));
    }
}

#[cfg(target_os = "macos")]
static NEXT_JOB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[cfg(target_os = "macos")]
async fn scanners(app: &AppHandle) -> CommandResult<Vec<Scanner>> {
    let id = NEXT_JOB.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || ica::start(id, None, sender))
        .map_err(|error| error.to_string())?;
    tokio::time::sleep(BROWSE_TIME).await;
    app.run_on_main_thread(move || ica::list(id))
        .map_err(|error| error.to_string())?;
    match receiver
        .await
        .map_err(|_| "the scanner search stopped".to_owned())??
    {
        ica::Outcome::Scanners(found) => Ok(found),
        ica::Outcome::Scanned => Ok(Vec::new()),
    }
}

#[cfg(target_os = "macos")]
async fn scan(app: &AppHandle, settings: ScanSettings, folder: &Path) -> CommandResult<()> {
    let id = NEXT_JOB.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (sender, mut receiver) = tokio::sync::oneshot::channel();
    let job = Some((settings, folder.to_path_buf()));
    app.run_on_main_thread(move || ica::start(id, job, sender))
        .map_err(|error| error.to_string())?;
    // No scanner showed up while browsing: say so instead of waiting for the whole scan time.
    let answer = match tokio::time::timeout(BROWSE_TIME * 3, &mut receiver).await {
        Ok(answer) => answer,
        Err(_) => {
            let _ = app.run_on_main_thread(move || ica::give_up_unless_open(id));
            match tokio::time::timeout(SCAN_TIMEOUT, &mut receiver).await {
                Ok(answer) => answer,
                Err(_) => {
                    let _ =
                        app.run_on_main_thread(move || ica::give_up(id, "the scan took too long"));
                    return Err("the scan took too long".into());
                }
            }
        }
    };
    let _ = app.run_on_main_thread(move || ica::forget(id));
    answer
        .map_err(|_| "the scan stopped".to_owned())?
        .map(|_| ())
}

#[cfg(windows)]
async fn scanners(_app: &AppHandle) -> CommandResult<Vec<Scanner>> {
    let output = tokio::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$manager = New-Object -ComObject WIA.DeviceManager; @($manager.DeviceInfos | Where-Object { $_.Type -eq 1 } | ForEach-Object { [pscustomobject]@{ Id = $_.DeviceID; Name = $_.Properties.Item('Name').Value } }) | ConvertTo-Json -Compress",
        ])
        .output()
        .await
        .map_err(|_| "PowerShell is not available on this computer".to_owned())?;
    let listed: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    let entries = match listed {
        Value::Array(entries) => entries,
        Value::Null => Vec::new(),
        one => vec![one],
    };
    Ok(entries
        .iter()
        .filter_map(|entry| {
            Some(Scanner {
                id: entry.get("Id")?.as_str()?.to_owned(),
                name: entry.get("Name")?.as_str()?.to_owned(),
                sources: Vec::new(),
            })
        })
        .collect())
}

#[cfg(windows)]
async fn scan(_app: &AppHandle, settings: ScanSettings, folder: &Path) -> CommandResult<()> {
    // WIA's own scan dialog (it lets the person pick the scanner, source, and colour); the page is
    // saved as PNG in the folder. `settings` are the dialog's to show.
    let _ = settings;
    let target = folder.join("Scan 1.png");
    let script = format!(
        "$dialog = New-Object -ComObject WIA.CommonDialog; $image = $dialog.ShowAcquireImage(1, 0, 131072, '{{B96B3CAF-0728-11D3-9D7B-0000F81EF32E}}', $false, $true, $false); if ($image) {{ $image.SaveFile('{}') }}",
        target.to_string_lossy().replace('\'', "''")
    );
    let status = tokio::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", &script])
        .status()
        .await
        .map_err(|_| "PowerShell is not available on this computer".to_owned())?;
    if !status.success() {
        return Err("the scanner did not scan".into());
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", windows)))]
async fn scanners(_app: &AppHandle) -> CommandResult<Vec<Scanner>> {
    let output = tokio::process::Command::new("scanimage")
        .args(["--formatted-device-list=%d\t%v %m%n"])
        .output()
        .await
        .map_err(|_| "this computer has no SANE (scanimage) to scan with".to_owned())?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (id, name) = line.split_once('\t')?;
            Some(Scanner {
                id: id.trim().to_owned(),
                name: name.trim().to_owned(),
                sources: Vec::new(),
            })
        })
        .collect())
}

#[cfg(not(any(target_os = "macos", windows)))]
async fn scan(_app: &AppHandle, settings: ScanSettings, folder: &Path) -> CommandResult<()> {
    let mut command = tokio::process::Command::new("scanimage");
    if let Some(device) = &settings.scanner {
        command.arg(format!("--device-name={device}"));
    }
    command.args([
        "--format=png",
        &format!("--resolution={}", settings.resolution.unwrap_or(300)),
    ]);
    if let Some(mode) = settings.color.as_deref() {
        command.arg(format!(
            "--mode={}",
            match mode {
                "bw" => "Lineart",
                "gray" => "Gray",
                _ => "Color",
            }
        ));
    }
    if settings.source.as_deref() == Some("feeder") {
        command.arg(format!(
            "--batch={}",
            folder.join("Scan %d.png").to_string_lossy()
        ));
        command.arg("--source=ADF");
    } else {
        command.arg(format!(
            "--output-file={}",
            folder.join("Scan 1.png").to_string_lossy()
        ));
    }
    let status = command
        .status()
        .await
        .map_err(|_| "this computer has no SANE (scanimage) to scan with".to_owned())?;
    if !status.success() {
        return Err("the scanner did not scan".into());
    }
    Ok(())
}

/// `ListScanners`: the scanners the system sees now.
#[tauri::command]
pub async fn list_scanners(app: AppHandle) -> CommandResult {
    Ok(json!({ "scanners": scanners(&app).await? }))
}

/// `ScanImages`: scans with `settings` and answers the pages as images (`{ name, mime, base64 }`).
#[tauri::command]
pub async fn scan_images(
    app: AppHandle,
    state: State<'_, Desktop>,
    request: Option<Value>,
) -> CommandResult {
    let settings: ScanSettings =
        serde_json::from_value(request.unwrap_or(Value::Null)).unwrap_or_default();
    let settings = checked(settings);
    let folder = scan_folder(&state).map_err(|_| "the scan has no folder to go to".to_owned())?;
    let scanned = scan(&app, settings, &folder).await;
    let read = folder.clone();
    let images = tauri::async_runtime::spawn_blocking(move || read_images(&read))
        .await
        .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_dir_all(&folder);
    scanned?;
    Ok(json!({ "images": images }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keep_known_values() {
        let asked = ScanSettings {
            scanner: Some("s\u{7}1".into()),
            source: Some("tray".into()),
            color: Some("gray".into()),
            resolution: Some(5000),
        };
        assert_eq!(
            checked(asked),
            ScanSettings {
                scanner: None,
                source: None,
                color: Some("gray".into()),
                resolution: Some(300)
            }
        );
    }

    #[test]
    fn scanned_files_become_images_in_order() -> std::io::Result<()> {
        let folder = tempfile::tempdir()?;
        std::fs::write(folder.path().join("Scan.png"), b"one")?;
        std::fs::write(folder.path().join("notes.txt"), b"skip")?;
        let images = read_images(folder.path());
        assert_eq!(images.len(), 1);
        assert_eq!(images[0]["name"], "Scan 1.png");
        assert_eq!(images[0]["mime"], "image/png");
        assert_eq!(images[0]["base64"], BASE64.encode(b"one"));
        Ok(())
    }
}
