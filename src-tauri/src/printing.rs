//! Printing without the system's dialog, for a kit's own print dialog (Kition Desktop host actions
//! `print.printers`, `print.options`, and `print.submit`; docs/kits.md): the printers of this
//! computer, what each offers (paper, tray, two-sided, grayscale), and a job of a PDF the kit
//! made, with the settings the person chose in the kit. macOS and Linux go through CUPS (`lpstat`,
//! `lpoptions`, `lp`); Windows lists its printers with PowerShell and prints with Windows' own PDF
//! renderer on a printer device context made from the settings (`pdf::print_on_printer`).
//!
//! Every value a job names is checked against what the printer offers, and command-line values
//! are passed as separate arguments, so a kit cannot reach anything but the printer's own choices.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[cfg(windows)]
use crate::pdf;
use crate::request::Request;

type CommandResult<T = Value> = Result<T, String>;

/// One printer, as the kit's dialog lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Printer {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// One choice of a printer's option: the value a job names, and its label.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

/// What a printer offers, and what it does when a job names nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Options {
    pub papers: Vec<Choice>,
    pub trays: Vec<Choice>,
    /// `none`, `long-edge`, `short-edge`: the two-sided modes it has.
    pub duplex: Vec<String>,
    /// It prints in colour (so grayscale is a choice).
    pub color: bool,
    pub defaults: Defaults,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Defaults {
    pub paper: Option<String>,
    pub tray: Option<String>,
    pub duplex: String,
    pub grayscale: bool,
}

/// A job's settings, as the kit sends them; `printer` is a printer's `id`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Job {
    pub printer: String,
    pub title: String,
    pub copies: Option<u32>,
    pub collate: Option<bool>,
    /// Pages, 1-based: `1-3,5`.
    pub pages: Option<String>,
    pub paper: Option<String>,
    pub tray: Option<String>,
    pub duplex: Option<String>,
    pub grayscale: Option<bool>,
    /// `portrait` or `landscape`.
    pub orientation: Option<String>,
}

const MAX_COPIES: u32 = 999;

/// A value safe to name on a command line and in a CUPS option: letters, digits, `._-+`.
#[cfg(any(unix, test))]
fn plain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
}

/// The pages of a job as 1-based inclusive ranges, or `None` when `pages` is not `1-3,5` and the like.
pub fn page_ranges(pages: &str) -> Option<Vec<(u32, u32)>> {
    let mut ranges = Vec::new();
    for part in pages.split(',') {
        let part = part.trim();
        let (from, to) = part.split_once('-').unwrap_or((part, part));
        let from: u32 = from.trim().parse().ok()?;
        let to: u32 = to.trim().parse().ok()?;
        if from == 0 || to < from {
            return None;
        }
        ranges.push((from, to));
    }
    (!ranges.is_empty()).then_some(ranges)
}

/// Checks a job against the printer's options; answers what is wrong, in plain words.
pub fn check(job: &Job, printers: &[Printer], options: &Options) -> Result<(), String> {
    if !printers.iter().any(|printer| printer.id == job.printer) {
        return Err("this printer is not on this computer".into());
    }
    if job
        .copies
        .is_some_and(|copies| copies == 0 || copies > MAX_COPIES)
    {
        return Err(format!("copies are 1 to {MAX_COPIES}"));
    }
    if job
        .pages
        .as_deref()
        .is_some_and(|pages| page_ranges(pages).is_none())
    {
        return Err("pages are numbers and ranges such as 1-3,5".into());
    }
    let offered = |value: &Option<String>, choices: &[Choice], what: &str| match value {
        Some(value) if !choices.iter().any(|choice| &choice.id == value) => {
            Err(format!("the printer has no {what} {value:?}"))
        }
        _ => Ok(()),
    };
    offered(&job.paper, &options.papers, "paper")?;
    offered(&job.tray, &options.trays, "tray")?;
    if let Some(duplex) = &job.duplex
        && !options.duplex.iter().any(|mode| mode == duplex)
    {
        return Err(format!("the printer does not print {duplex:?}"));
    }
    if let Some(orientation) = &job.orientation
        && orientation != "portrait"
        && orientation != "landscape"
    {
        return Err("orientation is portrait or landscape".into());
    }
    Ok(())
}

// --- CUPS (macOS, Linux) ---------------------------------------------------

/// `lpstat -e` (one destination per line) and `lpstat -d` (`system default destination: NAME`).
#[cfg(any(unix, test))]
pub fn parse_printers(listed: &str, default: &str) -> Vec<Printer> {
    let default = default
        .lines()
        .find_map(|line| {
            line.rsplit_once(": ")
                .map(|(_, name)| name.trim().to_owned())
        })
        .unwrap_or_default();
    listed
        .lines()
        .map(str::trim)
        .filter(|name| plain(name))
        .map(|name| Printer {
            id: name.to_owned(),
            name: name.replace('_', " "),
            default: name == default,
        })
        .collect()
}

/// `lpoptions -p NAME -l`: lines such as `PageSize/Media Size: Letter *A4` (the default starred).
#[cfg(any(unix, test))]
pub fn parse_options(listed: &str) -> Options {
    let mut options = Options {
        duplex: vec!["none".into()],
        defaults: Defaults {
            duplex: "none".into(),
            ..Defaults::default()
        },
        ..Options::default()
    };
    for line in listed.lines() {
        let Some((key, choices)) = line.split_once(':') else {
            continue;
        };
        let key = key.split('/').next().unwrap_or_default().trim();
        let mut values = Vec::new();
        let mut default = None;
        for value in choices.split_whitespace() {
            let (value, starred) = match value.strip_prefix('*') {
                Some(value) => (value, true),
                None => (value, false),
            };
            if !plain(value) {
                continue;
            }
            if starred {
                default = Some(value.to_owned());
            }
            values.push(value.to_owned());
        }
        let choices = || {
            values
                .iter()
                .map(|value| Choice {
                    id: value.clone(),
                    name: value.replace(['_', '.'], " "),
                })
                .collect::<Vec<_>>()
        };
        match key {
            "PageSize" | "media" => {
                options.papers = choices();
                options.defaults.paper = default;
            }
            "InputSlot" => {
                options.trays = choices();
                options.defaults.tray = default;
            }
            "Duplex" | "sides" => {
                for value in &values {
                    let mode = duplex_mode(value);
                    if let Some(mode) = mode
                        && !options.duplex.iter().any(|known| known == mode)
                    {
                        options.duplex.push(mode.into());
                    }
                }
                if let Some(mode) = default.as_deref().and_then(duplex_mode) {
                    options.defaults.duplex = mode.into();
                }
            }
            "ColorModel" | "print-color-mode" => {
                let gray = |value: &str| {
                    let value = value.to_ascii_lowercase();
                    value.contains("gray")
                        || value.contains("grey")
                        || value == "monochrome"
                        || value == "black"
                };
                options.color = values.iter().any(|value| !gray(value));
                options.defaults.grayscale = default.as_deref().is_some_and(gray);
            }
            _ => {}
        }
    }
    options
}

#[cfg(any(unix, test))]
fn duplex_mode(value: &str) -> Option<&'static str> {
    match value {
        "None" | "one-sided" => Some("none"),
        "DuplexNoTumble" | "two-sided-long-edge" => Some("long-edge"),
        "DuplexTumble" | "two-sided-short-edge" => Some("short-edge"),
        _ => None,
    }
}

/// The `lp` arguments of a checked job, before the file.
#[cfg(any(unix, test))]
pub fn lp_arguments(job: &Job) -> Vec<String> {
    let mut arguments = vec!["-d".to_owned(), job.printer.clone()];
    let title: String = job
        .title
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if !title.is_empty() {
        arguments.extend(["-t".to_owned(), title]);
    }
    if let Some(copies) = job.copies {
        arguments.extend(["-n".to_owned(), copies.to_string()]);
    }
    let mut option = |value: String| arguments.extend(["-o".to_owned(), value]);
    if job.collate == Some(true) {
        option("collate=true".into());
    }
    if let Some(pages) = &job.pages {
        option(format!("page-ranges={}", pages.replace(' ', "")));
    }
    if let Some(paper) = &job.paper {
        option(format!("media={paper}"));
    }
    if let Some(tray) = &job.tray {
        option(format!("InputSlot={tray}"));
    }
    if let Some(duplex) = &job.duplex {
        option(format!(
            "sides={}",
            match duplex.as_str() {
                "long-edge" => "two-sided-long-edge",
                "short-edge" => "two-sided-short-edge",
                _ => "one-sided",
            }
        ));
    }
    if job.grayscale == Some(true) {
        option("print-color-mode=monochrome".into());
        option("ColorModel=Gray".into());
    }
    match job.orientation.as_deref() {
        Some("landscape") => option("orientation-requested=4".into()),
        Some("portrait") => option("orientation-requested=3".into()),
        _ => {}
    }
    arguments
}

/// `request id is NAME-12 (1 file(s))`: the job's id.
#[cfg(any(unix, test))]
pub fn parse_job(answer: &str) -> Option<String> {
    answer
        .split_whitespace()
        .skip_while(|word| *word != "is")
        .nth(1)
        .filter(|id| plain(id))
        .map(str::to_owned)
}

#[cfg(unix)]
async fn run(program: &str, arguments: &[String]) -> CommandResult<String> {
    let output = tokio::process::Command::new(program)
        .args(arguments)
        .env("LC_ALL", "C")
        .output()
        .await
        .map_err(|_| format!("{program} is not available on this computer"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(unix)]
async fn printers() -> CommandResult<Vec<Printer>> {
    let listed = run("lpstat", &["-e".to_owned()]).await.unwrap_or_default();
    let default = run("lpstat", &["-d".to_owned()]).await.unwrap_or_default();
    Ok(parse_printers(&listed, &default))
}

#[cfg(unix)]
async fn options(printer: &str) -> CommandResult<Options> {
    let listed = run(
        "lpoptions",
        &["-p".to_owned(), printer.to_owned(), "-l".to_owned()],
    )
    .await?;
    Ok(parse_options(&listed))
}

#[cfg(unix)]
async fn submit(job: &Job, bytes: Vec<u8>) -> CommandResult<Option<String>> {
    let file = std::env::temp_dir().join(format!("kition-print-{}.pdf", uuid::Uuid::new_v4()));
    tokio::fs::write(&file, &bytes)
        .await
        .map_err(|_| "the job could not be spooled".to_owned())?;
    let mut arguments = lp_arguments(job);
    arguments.extend(["--".to_owned(), file.to_string_lossy().into_owned()]);
    // `lp` copies the file to the spooler before it answers.
    let answer = run("lp", &arguments).await;
    let _ = tokio::fs::remove_file(&file).await;
    Ok(parse_job(&answer?))
}

// --- Windows ---------------------------------------------------------------

#[cfg(windows)]
async fn powershell(script: &str) -> CommandResult<Value> {
    let output = tokio::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .await
        .map_err(|_| "PowerShell is not available on this computer".to_owned())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(text.trim()).map_err(|error| error.to_string())
}

#[cfg(windows)]
async fn printers() -> CommandResult<Vec<Printer>> {
    let listed = powershell(
        "Get-CimInstance Win32_Printer | Select-Object Name,Default | ConvertTo-Json -Compress",
    )
    .await?;
    let entries = match listed {
        Value::Array(entries) => entries,
        Value::Null => Vec::new(),
        one => vec![one],
    };
    Ok(entries
        .iter()
        .filter_map(|entry| {
            let name = entry.get("Name")?.as_str()?.to_owned();
            (!name.is_empty() && name.len() <= 200 && !name.chars().any(char::is_control)).then(
                || Printer {
                    id: name.clone(),
                    name,
                    default: entry
                        .get("Default")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                },
            )
        })
        .collect())
}

/// The papers Kition names to a Windows printer (`DMPAPER_*`).
#[cfg(windows)]
pub const WINDOWS_PAPERS: [(&str, &str, i16); 6] = [
    ("A4", "A4", 9),
    ("Letter", "Letter", 1),
    ("Legal", "Legal", 5),
    ("A3", "A3", 8),
    ("A5", "A5", 11),
    ("Tabloid", "Tabloid", 3),
];

#[cfg(windows)]
async fn options(printer: &str) -> CommandResult<Options> {
    let quoted = printer.replace('\'', "''");
    let configured = powershell(&format!(
        "Get-PrintConfiguration -PrinterName '{quoted}' | Select-Object PaperSize,DuplexingMode,Color | ConvertTo-Json -Compress"
    ))
    .await
    .unwrap_or(Value::Null);
    let paper = configured
        .get("PaperSize")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let duplex = match configured.get("DuplexingMode").and_then(Value::as_str) {
        Some("TwoSidedLongEdge") => "long-edge",
        Some("TwoSidedShortEdge") => "short-edge",
        _ => "none",
    };
    Ok(Options {
        papers: WINDOWS_PAPERS
            .iter()
            .map(|(id, name, _)| Choice {
                id: (*id).into(),
                name: (*name).into(),
            })
            .collect(),
        trays: vec![Choice {
            id: "auto".into(),
            name: "Automatic".into(),
        }],
        duplex: vec!["none".into(), "long-edge".into(), "short-edge".into()],
        color: true,
        defaults: Defaults {
            paper: paper.filter(|paper| {
                WINDOWS_PAPERS
                    .iter()
                    .any(|(id, _, _)| *id == paper.as_str())
            }),
            tray: Some("auto".into()),
            duplex: duplex.into(),
            grayscale: configured.get("Color").and_then(Value::as_bool) == Some(false),
        },
    })
}

#[cfg(windows)]
async fn submit(job: &Job, bytes: Vec<u8>) -> CommandResult<Option<String>> {
    let settings = pdf::PrinterSettings {
        printer: job.printer.clone(),
        paper: job
            .paper
            .as_deref()
            .and_then(|paper| WINDOWS_PAPERS.iter().find(|(id, _, _)| *id == paper))
            .map(|(_, _, code)| *code),
        landscape: job
            .orientation
            .as_deref()
            .map(|orientation| orientation == "landscape"),
        duplex: job.duplex.clone(),
        grayscale: job.grayscale == Some(true),
        copies: job.copies.unwrap_or(1),
        pages: job.pages.as_deref().and_then(page_ranges),
    };
    pdf::print_on_printer(bytes, job.title.clone(), settings).await?;
    Ok(None)
}

// --- Commands --------------------------------------------------------------

/// `ListPrinters`: this computer's printers, the default one marked.
#[tauri::command]
pub async fn list_printers() -> CommandResult {
    Ok(json!({ "printers": printers().await? }))
}

/// `PrinterOptions`: what the printer `printer` offers.
#[tauri::command]
pub async fn printer_options(request: Option<Value>) -> CommandResult {
    let printer = Request::new(request).str("printer");
    if !printers().await?.iter().any(|known| known.id == printer) {
        return Err("this printer is not on this computer".into());
    }
    Ok(json!({ "options": options(&printer).await? }))
}

/// `SubmitPrintJob`: prints the PDF (the raw body) with the job in the `kition-print-job` header
/// (JSON, percent-encoded), checked against the printer's options first. Answers the job's id,
/// when the system gives one.
#[tauri::command]
pub async fn submit_print_job(request: tauri::ipc::Request<'_>) -> CommandResult {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("submit_print_job takes the PDF as raw bytes".into());
    };
    if !bytes.starts_with(b"%PDF-") {
        return Err("a print job is a PDF".into());
    }
    let header = request
        .headers()
        .get("kition-print-job")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let decoded = percent_encoding::percent_decode_str(header).decode_utf8_lossy();
    let job: Job =
        serde_json::from_str(&decoded).map_err(|_| "the print job is malformed".to_owned())?;
    let known = printers().await?;
    let offered = if known.iter().any(|printer| printer.id == job.printer) {
        options(&job.printer).await?
    } else {
        Options::default()
    };
    check(&job, &known, &offered)?;
    let id = submit(&job, bytes.clone()).await?;
    Ok(json!({ "job": id }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LPOPTIONS: &str = "PageSize/Media Size: Letter *A4 A5 Legal Env10\n\
        InputSlot/Paper Source: *Auto Tray1 Tray2 Manual\n\
        Duplex/2-Sided Printing: *None DuplexNoTumble DuplexTumble\n\
        ColorModel/Color Mode: *RGB Gray\n\
        Resolution/Resolution: *600dpi 1200dpi\n";

    #[test]
    fn reads_printers_and_their_options_from_cups() {
        let printers = parse_printers(
            "Office_Laser\nHome\n\n",
            "system default destination: Home\n",
        );
        assert_eq!(printers.len(), 2);
        assert_eq!(
            printers[0],
            Printer {
                id: "Office_Laser".into(),
                name: "Office Laser".into(),
                default: false
            }
        );
        assert!(printers[1].default);
        let options = parse_options(LPOPTIONS);
        assert_eq!(
            options
                .papers
                .iter()
                .map(|paper| paper.id.as_str())
                .collect::<Vec<_>>(),
            ["Letter", "A4", "A5", "Legal", "Env10"]
        );
        assert_eq!(options.trays.len(), 4);
        assert_eq!(options.duplex, ["none", "long-edge", "short-edge"]);
        assert!(options.color);
        assert_eq!(
            options.defaults,
            Defaults {
                paper: Some("A4".into()),
                tray: Some("Auto".into()),
                duplex: "none".into(),
                grayscale: false
            }
        );
        let gray = parse_options("ColorModel/Color Mode: *Gray\n");
        assert!(!gray.color && gray.defaults.grayscale);
    }

    #[test]
    fn a_job_names_only_what_the_printer_offers() {
        let printers = parse_printers("Home\n", "");
        let options = parse_options(LPOPTIONS);
        let job = Job {
            printer: "Home".into(),
            title: "Q3\nreport".into(),
            copies: Some(2),
            collate: Some(true),
            pages: Some("1-3, 5".into()),
            paper: Some("A4".into()),
            tray: Some("Tray2".into()),
            duplex: Some("short-edge".into()),
            grayscale: Some(true),
            orientation: Some("landscape".into()),
        };
        assert_eq!(check(&job, &printers, &options), Ok(()));
        assert_eq!(
            lp_arguments(&job),
            [
                "-d",
                "Home",
                "-t",
                "Q3report",
                "-n",
                "2",
                "-o",
                "collate=true",
                "-o",
                "page-ranges=1-3,5",
                "-o",
                "media=A4",
                "-o",
                "InputSlot=Tray2",
                "-o",
                "sides=two-sided-short-edge",
                "-o",
                "print-color-mode=monochrome",
                "-o",
                "ColorModel=Gray",
                "-o",
                "orientation-requested=4"
            ]
        );
        for wrong in [
            Job {
                printer: "Elsewhere".into(),
                ..job.clone()
            },
            Job {
                paper: Some("A4 -o x".into()),
                ..job.clone()
            },
            Job {
                tray: Some("Tray9".into()),
                ..job.clone()
            },
            Job {
                pages: Some("3-1".into()),
                ..job.clone()
            },
            Job {
                copies: Some(0),
                ..job.clone()
            },
            Job {
                orientation: Some("upside".into()),
                ..job.clone()
            },
        ] {
            assert!(check(&wrong, &printers, &options).is_err(), "{wrong:?}");
        }
        assert!(
            check(
                &Job {
                    duplex: Some("long-edge".into()),
                    ..job.clone()
                },
                &printers,
                &parse_options("")
            )
            .is_err()
        );
    }

    #[test]
    fn pages_and_job_ids() {
        assert_eq!(page_ranges("1-3,5"), Some(vec![(1, 3), (5, 5)]));
        assert_eq!(page_ranges("0"), None);
        assert_eq!(page_ranges("a"), None);
        assert_eq!(
            parse_job("request id is Home-12 (1 file(s))\n").as_deref(),
            Some("Home-12")
        );
        assert_eq!(parse_job("").as_deref(), None);
    }
}
