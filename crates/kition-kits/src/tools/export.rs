// Copied from kition-sdk crates/kition-kits/src/tools/export.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `<prefix>_export` (KHP A41): writes the document to a new file in one of the formats the kit
//! exports, through its engine's export command ([`KitExport`]). The command never writes a file
//! itself. It answers the file as base64 in the field the kit names, or, for a file of any size and
//! for several files (a picture per page, a song's stems), as the engine's outputs (`outputs`,
//! engine contract E16), whose bytes Kition takes in chunks ([`take`]). Kition writes each as a
//! new file only: when `to` exists, the next free name (`Logo 2.png`) is used instead (A29).
//!
//! The export goes where the kit's other tools go (A7): the agent's draft, the file's open
//! editor, or the headless kit. Each passes the kit's own fixed parameters, so the open editor and
//! the headless kit export the same thing (A26). An export is never an edit: nothing is saved,
//! and whether the kit reports the command as a change (a view revision) is not looked at.
//!
//! A file asked for in the format it already is (`Deck.pptx` as pptx) is its own export
//! ([`own_format`]): the answer says so, and a `to` elsewhere gets a copy.

use base64::Engine as _;
use serde_json::{Map, Value, json};

use super::errors::{ErrorCode, KitToolError};
use super::{KitToolOutput, KitToolResult, draft_editor, kit_path, live, reads_headless_draft, short, text_field};
use crate::bridge::LiveDocument;
use crate::drafts;
use crate::manager::{Caller, KitDefinition, KitExport, KitManager};

/// The formats `kit` exports for the agent, for a message: `png, jpg, svg, or pdf`.
pub(super) fn listed(export: &KitExport) -> String {
    match export.formats {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{}, or {last}", rest.join(", ")),
    }
}

/// The format and the new file's path: `format` or the extension of `to`, which must be one the
/// kit exports; `to` without an extension takes the format's.
pub(super) fn target(input: &Value, export: &KitExport) -> Result<(String, String), KitToolError> {
    let to = text_field(input, "to");
    if to.is_empty() {
        return Err(KitToolError::invalid("missing `to`, the new file's workspace path"));
    }
    let name = to.rsplit('/').next().unwrap_or(&to);
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    let asked = text_field(input, "format").to_ascii_lowercase();
    let format = if asked.is_empty() { extension.clone().unwrap_or_default() } else { asked };
    if !export.formats.contains(&format.as_str()) {
        return Err(KitToolError::invalid(format!(
            "cannot export {}: the formats are {}",
            if format.is_empty() { "a file without a format".to_owned() } else { format!("`{format}`") },
            listed(export)
        )));
    }
    match extension {
        None => Ok((format.clone(), format!("{to}.{format}"))),
        Some(extension) if extension == format => Ok((format, to)),
        Some(extension) => Err(KitToolError::invalid(format!("`{to}` ends in .{extension}, not .{format}: name the new file for its format"))),
    }
}

/// The command's parameters: the agent's `options`, then the kit's fixed ones and `format`. A
/// `path` never reaches the kit: Kition writes the file.
pub(super) fn params(export: &KitExport, format: &str, options: Option<&Value>) -> Result<Map<String, Value>, KitToolError> {
    let mut params = match options {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(options)) => options.clone(),
        Some(_) => return Err(KitToolError::invalid("`options` must be an object")),
    };
    let fixed: Map<String, Value> = serde_json::from_str(export.params)
        .map_err(|error| KitToolError::new(ErrorCode::Failed, format!("the kit's export parameters are not a JSON object: {error}")))?;
    for (key, value) in fixed {
        params.entry(key).or_insert(value);
    }
    params.remove("path");
    params.insert("format".into(), json!(format));
    Ok(params)
}

/// Resolve sound cues in the calling workspace before choosing the native or live
/// document. The kit receives only the requested recording, never a path to open.
fn scene_audio(kits: &KitManager, params: &mut Map<String, Value>) -> Result<(), KitToolError> {
    resolve_audio(kits, params, true)
}

fn resolve_audio(kits: &KitManager, params: &mut Map<String, Value>, scene: bool) -> Result<(), KitToolError> {
    use std::io::Read;
    let Some(audio) = params.get_mut("audio") else {
        return Ok(());
    };
    let cues = audio.as_array_mut().filter(|c| c.len() <= 128).ok_or_else(|| KitToolError::invalid("audio takes up to 128 cues"))?;
    let mut remaining = 64_usize << 20;
    let too_large = || KitToolError::invalid("encoded recordings exceed 64 MiB");
    for cue in cues {
        let cue = cue.as_object_mut().ok_or_else(|| KitToolError::invalid("expected a sound cue"))?;
        if let Some(path) = cue.remove("path") {
            if cue.contains_key("wav") || cue.contains_key("data") || cue.contains_key("name") {
                return Err(KitToolError::invalid("give one recording per cue"));
            }
            let name = path.as_str().filter(|n| !n.is_empty()).ok_or_else(|| KitToolError::invalid("a cue path names a workspace recording"))?;
            let source = kits.resolve(name)?;
            let unreadable = || KitToolError::invalid(format!("cannot read the recording `{name}`"));
            if !source.is_file() {
                return Err(unreadable());
            }
            let mut bytes = Vec::new();
            let limit = remaining / 4 * 3;
            std::fs::File::open(source).map_err(|_| unreadable())?.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(|_| unreadable())?;
            if bytes.len() > limit {
                return Err(too_large());
            }
            let ext = std::path::Path::new(name).extension().and_then(|s| s.to_str()).unwrap_or_default();
            let field = if scene && ext.eq_ignore_ascii_case("wav") {
                if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
                    return Err(KitToolError::invalid("expected a WAV recording"));
                }
                "wav"
            } else {
                cue.insert("name".into(), Value::String(format!("audio.{ext}")));
                "data"
            };
            cue.insert(field.into(), Value::String(base64::engine::general_purpose::STANDARD.encode(bytes)));
        }
        let field = if scene && cue.contains_key("wav") {
            if cue.contains_key("data") || cue.contains_key("name") {
                return Err(KitToolError::invalid("give one recording per cue"));
            }
            "wav"
        } else {
            "data"
        };
        let data = cue.get(field).and_then(Value::as_str).ok_or_else(|| KitToolError::invalid("a cue needs a recording path or data"))?;
        remaining = remaining.checked_sub(data.len()).ok_or_else(too_large)?;
    }
    Ok(())
}

/// Rendering a saved movie in the native kit leaves the editor responsive.
/// Unsaved work must be read where it lives. Drafts have their own route.
fn native_movie(id: &str, format: &str, dirty: bool) -> bool {
    !dirty && matches!((id, format), ("kit.motion", "webm" | "mp4") | ("kit.film" | "kit.slide" | "kit.scene" | "kit.photo", "mp4"))
}

/// The export parameters aimed at `comp`. (Indexing a `Map` by a key it lacks panics, which
/// dropped the gateway's connection mid-call: insert instead.)
fn on_comp(mut params: Map<String, Value>, comp: Value) -> Map<String, Value> {
    params.insert("comp".into(), comp);
    params
}

/// The exported file from the command's answer: base64 in `export.data`.
pub(super) fn decode(export: &KitExport, answer: Option<&Value>) -> Result<Vec<u8>, KitToolError> {
    let data = answer
        .and_then(|answer| answer.get(export.data))
        .and_then(Value::as_str)
        .ok_or_else(|| KitToolError::new(ErrorCode::Failed, format!("`{}` answered no `{}` with the file", export.command, export.data)))?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|error| KitToolError::new(ErrorCode::Failed, format!("the kit sent an unreadable file: {error}")))
}

/// `to`, or the first of `name 2.ext`, `name 3.ext`, ... that `taken` says is free.
pub(crate) fn free_name(to: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(to) {
        return to.to_owned();
    }
    let (stem, extension) = match to.rsplit_once('.') {
        Some((stem, extension)) if !stem.ends_with('/') && !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (to, String::new()),
    };
    (2..).map(|n| format!("{stem} {n}{extension}")).find(|candidate| !taken(candidate)).unwrap_or_else(|| to.to_owned())
}

/// The result of the steps an editor ran (`ai/run`): the first step's.
pub(super) fn first_result(answer: &Value) -> Option<&Value> {
    answer["completed"].get(0).and_then(|step| step.get("result"))
}

pub(super) async fn export(kits: &KitManager, kit: &'static KitDefinition, input: &Value, draft: bool) -> KitToolResult {
    let path = kit_path(input, kit)?;
    let explicit = input.get("draft").and_then(Value::as_bool) == Some(true);
    if !explicit && let Some(answer) = own_format(kits, kit, &path, input, draft).await? {
        return Ok(answer);
    }
    let Some(export) = &kit.agent.export else {
        return Err(KitToolError::new(ErrorCode::Unsupported, format!("{} cannot export files for the agent", short(kit))));
    };
    let (format, to) = target(input, export)?;
    let mut params = params(export, &format, input.get("options"))?;
    if kit.id == "kit.scene" && format == "mp4" {
        scene_audio(kits, &mut params)?;
    } else if matches!(kit.id, "kit.photo" | "kit.html" | "kit.design") && format == "mp4" {
        resolve_audio(kits, &mut params, false)?;
    }
    // The document a headless export reads, for a picture format's pages ([`headless`]).
    let mut headless_document = None;
    // The draft exported, as every answer about a draft says it (KHP A12); none for the file.
    let mut state = None;
    let (Exported { files, note, warnings }, live_editor, from_draft) = if reads_headless_draft(kits, kit, &path, draft, explicit).await {
        let id = drafts::document(kits, kit, &path, false).await?;
        headless_document = Some(id.clone());
        state = Some(drafts::held_state(kits, &path, &id).await?);
        (headless(kits, kit.id, &id, export, params.clone()).await?, false, true)
    } else if draft && !kits.headless_drafts() && (live(kits, kit, &path).await.is_some() || explicit) {
        let document = draft_editor(kits, kit, &path).await?;
        state = super::live_draft_state(kits, &document).await;
        (in_editor(kits, kit, &document, export, &params, true).await?, true, true)
    } else if let Some(document) = live(kits, kit, &path).await {
        // A saved movie can be encoded by the native kit. Preserve the composition selected in the
        // editor, including when the file contains several. Drafts and unsaved edits stay live, and
        // so does every export of a kit whose headless executable is not here.
        let native = if native_movie(kit.id, &format, document.dirty) && kits.has_executable(kit.id) {
            let view = kits.open(Caller::Agent, &path).await?;
            if view.dirty || view.conflict {
                None
            } else if kit.id != "kit.motion" {
                // The deck and the main sequence are independent of the editor's selection.
                Some((view, params.clone()))
            } else {
                let comp = if let Some(comp) = params.get("comp") {
                    Some(comp.clone())
                } else {
                    super::own_read(kits, &document, json!({"command":"comp.info","params":{}}))
                        .await
                        .ok()
                        .and_then(|answer| first_result(&answer)?.get("id").cloned())
                };
                comp.map(|comp| (view, on_comp(params.clone(), comp)))
            }
        } else {
            None
        };
        if let Some((view, movie_params)) = native {
            (headless(kits, view.kit_id, &view.document_id, export, movie_params).await?, false, false)
        } else {
            (in_editor(kits, kit, &document, export, &params, false).await?, true, false)
        }
    } else {
        let view = kits.open(Caller::Agent, &path).await?;
        headless_document = Some(view.document_id.clone());
        (headless(kits, view.kit_id, &view.document_id, export, params.clone()).await?, false, false)
    };
    let what = if from_draft { format!("your draft of `{path}`") } else { format!("`{path}`") };
    // Each file with its name before a free one is found, and the page a picture shows.
    let several: Vec<(String, Option<u64>, Vec<u8>)> = match files {
        Files::One(bytes) => {
            let written = kits.write_new_file(&to, &bytes)?;
            let mut summary = format!("Exported {what} as {} to `{written}` ({} bytes).", format.to_ascii_uppercase(), bytes.len());
            let mut answer = json!({
                "files": [{ "path": written, "version": drafts::sha256(&bytes), "created": true }],
                "format": format,
                "bytes": bytes.len(),
                "live": live_editor,
            });
            super::say_draft(&mut answer, state);
            // A picture holds one page: say which, when the document has more and none was asked for.
            let shown = match headless_document.as_deref().filter(|_| one_picture(&format) && params.get("pages").is_none()) {
                Some(id) => one_page_of_several(kits, kit.id, id, &format, &written).await,
                None => None,
            };
            say_note(&mut summary, &mut answer, note.into_iter().chain(shown).collect());
            say_warnings(&mut summary, &mut answer, warnings);
            return Ok(KitToolOutput::new(summary, answer));
        }
        Files::Pages(pages) => pages.into_iter().map(|(page, bytes)| (numbered(&to, page), Some(page), bytes)).collect(),
        Files::Several(outputs) => {
            let suggested: Vec<&str> = outputs.iter().map(|(name, _)| name.as_str()).collect();
            let names = named_apart(&to, &path, &suggested);
            names.into_iter().zip(outputs).map(|(name, (_, bytes))| (name, None, bytes)).collect()
        }
    };
    let pages = several.iter().all(|(_, page, _)| page.is_some());
    let mut files = Vec::new();
    let mut total = 0;
    for (name, page, bytes) in &several {
        let written = kits.write_new_file(name, bytes)?;
        total += bytes.len();
        let mut file = json!({ "path": written, "version": drafts::sha256(bytes), "created": true });
        if let Some(page) = page {
            file["page"] = json!(page);
        }
        files.push(file);
    }
    let names: Vec<String> = files.iter().filter_map(|file| file["path"].as_str().map(|path| format!("`{path}`"))).collect();
    let mut answer = json!({ "files": files, "format": format, "bytes": total, "live": live_editor });
    super::say_draft(&mut answer, state);
    let mut summary = format!(
        "Exported {what} as {}: {} ({total} bytes).",
        if pages {
            format!("{} pictures, one file per page", format.to_ascii_uppercase())
        } else {
            format!("{}, {} files", format.to_ascii_uppercase(), names.len())
        },
        names.join(", ")
    );
    say_note(&mut summary, &mut answer, note.into_iter().collect());
    say_warnings(&mut summary, &mut answer, warnings);
    Ok(KitToolOutput::new(summary, answer))
}

/// Says `notes` in an export's answer: in its text and as `note`.
fn say_note(summary: &mut String, answer: &mut Value, notes: Vec<String>) {
    if notes.is_empty() {
        return;
    }
    let note = notes.join(" ");
    summary.push(' ');
    summary.push_str(&note);
    answer["note"] = json!(note);
}

/// The most warnings an export's answer lists, and the most characters of one.
const WARNINGS: usize = 20;
const WARNING_CHARS: usize = 300;

/// Says what the files do not hold in an export's answer: in its text and as `warnings`, at most
/// [`WARNINGS`] of them and how many more there are.
fn say_warnings(summary: &mut String, answer: &mut Value, mut warnings: Vec<String>) {
    if warnings.is_empty() {
        return;
    }
    let more = warnings.len().saturating_sub(WARNINGS);
    warnings.truncate(WARNINGS);
    for warning in &mut warnings {
        if let Some((end, _)) = warning.char_indices().nth(WARNING_CHARS) {
            warning.truncate(end);
            warning.push('…');
        }
    }
    if more > 0 {
        warnings.push(format!("and {more} more"));
    }
    let listed: Vec<&str> = warnings.iter().map(|warning| warning.trim_end_matches('.')).collect();
    summary.push_str(&format!(" Warnings: {}.", listed.join("; ")));
    answer["warnings"] = json!(warnings);
}

/// What an export answered: its files, and what the kit says about them (the answer's `note`, for
/// example that the sheet the file holds is empty while another holds data, and its `warnings`
/// ([`warnings_of`]), for example an expression the format does not take).
struct Exported {
    files: Files,
    note: Option<String>,
    warnings: Vec<String>,
}

impl Exported {
    /// `files` with the note and the warnings of the kit's `answer`.
    fn with_note(files: Files, answer: Option<&Value>) -> Self {
        let said = |text: &Value| text.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
        let note = answer.and_then(|answer| said(&answer["note"]));
        Self { files, note, warnings: answer.map(warnings_of).unwrap_or_default() }
    }
}

/// The `warnings` of an export command's answer, what its file does not hold: the answer's own, then
/// those of each of its `files` and `outputs`, after the file's name. Each once.
fn warnings_of(answer: &Value) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |of: &Value, name: Option<&str>| {
        for warning in of["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|text| !text.is_empty()) {
            let warning = name.map_or_else(|| warning.to_owned(), |name| format!("{name}: {warning}"));
            if seen.insert(warning.clone()) {
                found.push(warning);
            }
        }
    };
    add(answer, None);
    for (list, name) in [("files", "name"), ("outputs", "suggestedName")] {
        for file in answer[list].as_array().into_iter().flatten() {
            add(file, file[name].as_str());
        }
    }
    found
}

/// The files of an export: one file, one picture per page, or several files.
enum Files {
    One(Vec<u8>),
    /// The page numbers (from 1) and their pictures.
    Pages(Vec<(u64, Vec<u8>)>),
    /// The names the kit suggests and their files.
    Several(Vec<(String, Vec<u8>)>),
}

/// The outputs of an answer that does not hold the file itself (`export.data`).
fn outputs_of<'a>(export: &KitExport, answer: Option<&'a Value>) -> Option<&'a Vec<Value>> {
    answer.filter(|answer| answer.get(export.data).is_none())?.get("outputs")?.as_array()
}

/// Takes the files of `outputs` (engine contract E16), each in chunks of `next` (base64) until its
/// `size`, and says what they are: the one file, a picture for each page of `params`, or files the
/// kit's names tell apart. Nothing is written unless every file is whole.
async fn take<F>(export: &KitExport, params: &Map<String, Value>, outputs: &[Value], mut next: impl FnMut(String) -> F) -> Result<Files, KitToolError>
where
    F: Future<Output = Result<String, KitToolError>>,
{
    let failed = |message: String| KitToolError::new(ErrorCode::Failed, message);
    let mut files = Vec::with_capacity(outputs.len());
    for output in outputs {
        let name = output["suggestedName"].as_str().unwrap_or_default();
        let (Some(id), Some(size)) = (output["id"].as_str(), output["size"].as_u64()) else {
            return Err(failed(format!("`{}` answered an output without its `id` and `size`", export.command)));
        };
        let mut bytes = Vec::new();
        loop {
            let chunk = base64::engine::general_purpose::STANDARD
                .decode(next(id.to_owned()).await.map_err(|error| error.context(&format!("taking `{name}`: ")))?)
                .map_err(|error| failed(format!("the kit sent an unreadable part of `{name}`: {error}")))?;
            let ended = chunk.is_empty();
            bytes.extend(chunk);
            let taken = bytes.len() as u64;
            if taken == size {
                break;
            }
            if ended || taken > size {
                return Err(failed(format!("the kit said `{name}` has {size} bytes and sent {taken}: nothing was written")));
            }
        }
        files.push((name.to_owned(), bytes));
    }
    if files.len() == 1
        && let Some((_, bytes)) = files.pop()
    {
        return Ok(Files::One(bytes));
    }
    if files.is_empty() {
        return Err(failed(format!("`{}` made no file", export.command)));
    }
    let format = params.get("format").and_then(Value::as_str).unwrap_or_default();
    Ok(match page_numbers(params.get("pages"), outputs).filter(|_| one_picture(format)) {
        Some(pages) => Files::Pages(pages.into_iter().zip(files.into_iter().map(|(_, bytes)| bytes)).collect()),
        None => Files::Several(files),
    })
}

/// Exports in the open editor `document`, from the agent's draft there when `draft`. An editor that
/// lists `outputs` hands over the files of an answer that names them.
async fn in_editor(
    kits: &KitManager,
    kit: &KitDefinition,
    document: &LiveDocument,
    export: &KitExport,
    params: &Map<String, Value>,
    draft: bool,
) -> Result<Exported, KitToolError> {
    let place = format!("{} the open {} editor: ", if draft { "on the draft in" } else { "in" }, short(kit));
    let failed = |error| KitToolError::from(error).context(&place);
    let ask = async |tool: &str, mut arguments: Value| {
        if draft {
            arguments["draft"] = json!(true);
        }
        kits.bridge().call(document, tool, arguments).await.map_err(failed)
    };
    let step = json!({ "command": export.command, "params": params });
    // A draft is the agent's: the host runs nothing on it.
    let answer = if draft {
        ask("run", json!({ "steps": [step], "save": false })).await?
    } else {
        super::own_read(kits, document, step).await.map_err(failed)?
    };
    let result = first_result(&answer);
    let files = match outputs_of(export, result).filter(|_| document.can("outputs")) {
        None => Files::One(decode(export, result)?),
        Some(outputs) => {
            take(export, params, outputs, async |output| {
                let chunk = ask("take_output", json!({ "output": output })).await?;
                chunk["data"].as_str().map(str::to_owned).ok_or_else(|| KitToolError::new(ErrorCode::Failed, "the editor answered no `data`"))
            })
            .await?
        }
    };
    Ok(Exported::with_note(files, result))
}

/// The formats whose file holds one picture: a document of several pages exports one of them.
fn one_picture(format: &str) -> bool {
    matches!(format, "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "svg")
}

/// Exports headless: the kit's answer of one file (`data`), or the files it answers as `outputs`.
/// A kit that does not hand outputs over (the feature `file.takeOutput`) and answers several
/// pictures exports each page of `pages` on its own. One turn on the document: a command between
/// would drop the outputs not taken yet.
async fn headless(
    kits: &KitManager,
    kit_id: &str,
    document_id: &str,
    export: &KitExport,
    params: Map<String, Value>,
) -> Result<Exported, KitToolError> {
    let key = kits.document_key(&json!({ "documentId": document_id }));
    kits.in_document(key, headless_inner(kits, kit_id, document_id, export, params)).await
}

async fn headless_inner(
    kits: &KitManager,
    kit_id: &str,
    document_id: &str,
    export: &KitExport,
    params: Map<String, Value>,
) -> Result<Exported, KitToolError> {
    let executed = kits.execute(Caller::User, kit_id, document_id, export.command, params.clone()).await?;
    let answer = executed.result.as_ref();
    let Some(outputs) = outputs_of(export, answer) else {
        return Ok(Exported::with_note(Files::One(decode(export, answer)?), answer));
    };
    if kits.hands_over_outputs(kit_id, document_id).await? {
        let files = take(export, &params, outputs, async |output| Ok(kits.take_output(kit_id, document_id, &output).await?)).await?;
        return Ok(Exported::with_note(files, answer));
    }
    let pages = page_numbers(params.get("pages"), outputs).ok_or_else(|| {
        KitToolError::new(
            ErrorCode::Failed,
            format!(
                "`{}` answered {} pictures, and the pages they show could not be told from `options.pages` ({}): give `pages` as page numbers and ranges counted from 1 (\"1-3,5\"), or export them one at a time",
                export.command,
                outputs.len(),
                params.get("pages").map_or_else(|| "not given".to_owned(), Value::to_string)
            ),
        )
    })?;
    let mut pictures = Vec::with_capacity(pages.len());
    let mut exported = Exported::with_note(Files::Pages(Vec::new()), answer);
    for page in pages {
        let mut one = params.clone();
        one.insert("pages".into(), json!(page.to_string()));
        let executed = kits.execute(Caller::User, kit_id, document_id, export.command, one).await?;
        let bytes = decode(export, executed.result.as_ref()).map_err(|error| error.context(&format!("page {page}: ")))?;
        // What this picture does not hold, where the answer for all of them did not say it.
        for warning in executed.result.as_ref().map(warnings_of).unwrap_or_default() {
            if !exported.warnings.contains(&warning) {
                exported.warnings.push(format!("page {page}: {warning}"));
            }
        }
        pictures.push((page, bytes));
    }
    exported.files = Files::Pages(pictures);
    Ok(exported)
}

/// The pages of `pages` (`"1-3,5"`, a number, or a list of them), counted from 1, when they are as
/// many as the kit's `outputs`; else the number each output's suggested name ends in
/// (`Deck 2.png`).
fn page_numbers(pages: Option<&Value>, outputs: &[Value]) -> Option<Vec<u64>> {
    fn ranges(text: &str, out: &mut Vec<u64>) -> Option<()> {
        for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
            match part.split_once('-') {
                Some((from, to)) => {
                    let (from, to) = (from.trim().parse::<u64>().ok()?, to.trim().parse::<u64>().ok()?);
                    if from == 0 || to < from || to - from > 10_000 {
                        return None;
                    }
                    out.extend(from..=to);
                }
                None => out.push(part.parse::<u64>().ok().filter(|page| *page > 0)?),
            }
        }
        Some(())
    }
    let mut asked = Vec::new();
    let parsed = match pages {
        Some(Value::String(text)) => ranges(text, &mut asked),
        Some(Value::Number(number)) => number.as_u64().filter(|page| *page > 0).map(|page| asked.push(page)),
        Some(Value::Array(items)) => items.iter().try_for_each(|item| match item {
            Value::String(text) => ranges(text, &mut asked),
            other => other.as_u64().filter(|page| *page > 0).map(|page| asked.push(page)),
        }),
        _ => None,
    };
    if parsed.is_some() && asked.len() == outputs.len() {
        return Some(asked);
    }
    outputs
        .iter()
        .map(|output| {
            let name = output["suggestedName"].as_str()?;
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            stem[stem.len() - digits..].parse::<u64>().ok().filter(|page| *page > 0)
        })
        .collect()
}

/// `to` for page `page`: `out.png` as `out-2.png`.
fn numbered(to: &str, page: u64) -> String {
    let (folder, name) = to.rsplit_once('/').map_or(("", to), |(folder, name)| (folder, name));
    let named = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem}-{page}.{extension}"),
        _ => format!("{name}-{page}"),
    };
    if folder.is_empty() { named } else { format!("{folder}/{named}") }
}

/// A new file's name for each of several outputs, from `to`: its folder and stem, then what tells
/// the output apart in the name the kit `suggested` (`mix.wav` and `Song - Drums.wav` make
/// `mix - Drums.wav`), and the output's own extension. The part left out is the stem of the
/// `document`'s file when every name starts with it, else what the names share up to a separator;
/// a name that shares nothing follows a `-` (`mix-Drums.wav`), as in the editor's export (CM-F11).
fn named_apart(to: &str, document: &str, suggested: &[&str]) -> Vec<String> {
    const SEPARATORS: [char; 4] = ['.', ' ', '_', '-'];
    fn split(name: &str) -> (&str, &str) {
        name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).unwrap_or((name, ""))
    }
    let (folder, file) = to.rsplit_once('/').map_or(("", to), |(folder, _)| to.split_at(folder.len() + 1));
    let (stem, extension) = split(file);
    // A suggested name is one file name, never a path.
    let names: Vec<String> =
        suggested.iter().map(|name| name.rsplit(['/', '\\']).next().unwrap_or_default().chars().filter(|c| !c.is_control()).collect()).collect();
    let separated =
        |prefix: &str| !prefix.is_empty() && names.iter().all(|name| name.strip_prefix(prefix).is_some_and(|rest| rest.starts_with(SEPARATORS)));
    let document = split(document.rsplit('/').next().unwrap_or(document)).0;
    let shared = if separated(document) {
        document
    } else {
        // The longest start all names share that ends where each goes on with a separator.
        let first = names.first().map(String::as_str).unwrap_or_default();
        let mut starts = first.char_indices().map(|(at, _)| first.split_at(at).0);
        starts.rfind(|start| separated(start)).unwrap_or_default().trim_end_matches(SEPARATORS)
    };
    names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let apart = if name.is_empty() {
                format!("-{}", index + 1)
            } else if shared.is_empty() {
                format!("-{name}")
            } else {
                name.strip_prefix(shared).unwrap_or(name).to_owned()
            };
            let own = if split(name).1.is_empty() && !extension.is_empty() { format!(".{extension}") } else { String::new() };
            format!("{folder}{stem}{apart}{own}")
        })
        .collect()
}

/// For a one-picture export of a document of several pages (its `slides` or `pages`) made without
/// `pages`: which page the file shows (the kit's current part, when it says) and how to write the
/// others. `None` for a document of one page.
async fn one_page_of_several(kits: &KitManager, kit_id: &str, document_id: &str, format: &str, written: &str) -> Option<String> {
    let view = kits.document(Caller::Agent, kit_id, document_id).await.ok()?;
    let (noun, count) = ["slides", "pages"].into_iter().find_map(|noun| Some((noun, view.details.get(noun)?.as_array()?.len())))?;
    if count < 2 {
        return None;
    }
    let one = noun.trim_end_matches('s');
    let state = kits.context(Caller::Agent, kit_id, document_id, "context.get", Map::new()).await.ok().flatten();
    let shown = state
        .as_ref()
        .and_then(|answer| answer["state"]["part"].get(one))
        .and_then(Value::as_u64)
        .map_or_else(|| format!("the kit's current {one}"), |number| format!("{one} {number}"));
    Some(format!(
        "A .{format} file holds one picture: `{written}` shows {shown} of {count} {noun}. To write every {one}, export again with `options: {{\"pages\": \"1-{count}\"}}` (one file each, `{}`, ...), or as pdf for one file of all.",
        numbered(written, 1)
    ))
}

/// An export to the format the file already is (`Deck.pptx` as pptx, `report.docx` as docx): the
/// file itself is the export. Without `to`, or with `to` naming the file, the answer says so and
/// writes nothing; another `to` gets a copy of the file as it is on disk, under the next free name
/// (a new file never replaces one). Refused while the document holds edits its file does not have
/// yet; the answer says when the agent has a draft of it (`draft`, the server's mode), whose edits
/// the file does not have either. `None` when the asked format is another than the file's.
async fn own_format(kits: &KitManager, kit: &KitDefinition, path: &str, input: &Value, draft: bool) -> Result<Option<KitToolOutput>, KitToolError> {
    let own = path.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    let to = text_field(input, "to");
    let named = to.rsplit('/').next().unwrap_or(&to).rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    let asked = text_field(input, "format").trim_start_matches('.').to_ascii_lowercase();
    let format = if asked.is_empty() { named.clone().unwrap_or_default() } else { asked };
    if own.is_empty() || format != own || named.as_ref().is_some_and(|named| *named != own) {
        return Ok(None);
    }
    let file = kits.resolve(path)?;
    if !file.is_file() {
        return Err(KitToolError::new(ErrorCode::NOT_FOUND, format!("there is no file `{path}` in the workspace: nothing was exported")));
    }
    let to = if !to.is_empty() && named.is_none() { format!("{to}.{own}") } else { to };
    let same = to.is_empty() || kits.resolve(&to).is_ok_and(|other| other == file);
    let summary = |files: Value, text: String| KitToolOutput::new(text, json!({ "files": files, "format": own, "already": true }));
    let unsaved = match live(kits, kit, path).await {
        Some(document) => document.dirty,
        None => kits.held(Caller::Agent, path).await.is_some_and(|view| view.dirty),
    };
    if unsaved {
        return Err(KitToolError::invalid(format!(
            "`{path}` has edits its file does not have yet: save it first (run a step with `save`), then export again; nothing was written"
        )));
    }
    let drafted = if reads_headless_draft(kits, kit, path, draft, false).await {
        " The edits of your draft are not in it: they are once the person merged the draft."
    } else {
        ""
    };
    if same {
        return Ok(Some(summary(
            json!([{ "path": path, "created": false }]),
            format!("`{path}` already is a .{own} file: it is the export, and nothing was written. Give the person `{path}`.{drafted}"),
        )));
    }
    let bytes = std::fs::read(&file).map_err(|error| KitToolError::new(ErrorCode::Failed, format!("cannot read `{path}`: {error}")))?;
    let written = kits.write_new_file(&to, &bytes)?;
    Ok(Some(summary(
        json!([{ "path": written, "version": drafts::sha256(&bytes), "created": true }]),
        format!("`{path}` already is a .{own} file: copied it as it is to `{written}` ({} bytes).{drafted}", bytes.len()),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESIGN: KitExport = KitExport { command: "file.export", formats: &["png", "jpg", "svg", "pdf"], data: "data", params: r#"{"ids": []}"# };

    #[test]
    fn the_format_comes_from_the_call_or_the_new_files_extension() {
        let to = |input: Value| target(&input, &DESIGN).map_err(|error| error.message);
        assert_eq!(to(json!({ "to": "out/Screen.PNG" })), Ok(("png".into(), "out/Screen.PNG".into())));
        assert_eq!(to(json!({ "to": "out/Screen", "format": "svg" })), Ok(("svg".into(), "out/Screen.svg".into())));
        let wrong = to(json!({ "to": "Screen.gif" })).err().unwrap_or_default();
        assert!(wrong.contains("png, jpg, svg, or pdf"), "{wrong}");
        let mismatch = to(json!({ "to": "Screen.png", "format": "pdf" })).err().unwrap_or_default();
        assert!(mismatch.contains(".png, not .pdf"), "{mismatch}");
        assert!(to(json!({ "to": "Screen" })).is_err(), "no format at all");
        assert!(to(json!({})).is_err(), "`to` is required");
    }

    #[test]
    fn the_kits_fixed_parameters_win_and_no_path_reaches_the_kit() {
        let params = super::params(&DESIGN, "png", None).unwrap_or_default();
        assert_eq!(Value::Object(params), json!({ "ids": [], "format": "png" }));
        let options = json!({ "scale": 2, "ids": ["1:2"], "path": "/tmp/x.png", "format": "pdf" });
        let params = super::params(&DESIGN, "png", Some(&options)).unwrap_or_default();
        assert_eq!(
            Value::Object(params),
            json!({ "ids": ["1:2"], "scale": 2, "format": "png" }),
            "the agent may name layers; the format is the call's"
        );
        assert!(super::params(&DESIGN, "png", Some(&json!([1]))).is_err());
    }

    #[test]
    fn the_file_is_read_from_the_kits_answer_field() {
        let answer = json!({ "format": "png", "data": "iVBORw0KGgo=" });
        assert_eq!(decode(&DESIGN, Some(&answer)).unwrap_or_default(), b"\x89PNG\r\n\x1a\n");
        let scene = KitExport { data: "base64", ..DESIGN };
        let error = decode(&scene, Some(&answer)).err().map(|error| error.message);
        assert!(error.is_some_and(|message| message.contains("no `base64`")), "each kit names its own field");
        assert!(decode(&DESIGN, None).is_err());
    }

    /// A kit that answers several pictures as `outputs` and does not hand them over
    /// is asked for each page on its own: the pages come from `options.pages`, else from the
    /// numbers the outputs' suggested names end in; each file is named from `to` with its page.
    #[test]
    fn several_pictures_are_one_file_per_page_named_from_to() {
        let outputs = |names: &[&str]| names.iter().map(|name| json!({ "id": "o", "suggestedName": name })).collect::<Vec<_>>();
        let two = outputs(&["Deck 1.png", "Deck 3.png"]);
        assert_eq!(page_numbers(Some(&json!("1, 3")), &two), Some(vec![1, 3]));
        assert_eq!(page_numbers(Some(&json!([2, "4"])), &two), Some(vec![2, 4]));
        assert_eq!(page_numbers(Some(&json!("1-2")), &outputs(&["a.png", "b.png"])), Some(vec![1, 2]));
        assert_eq!(page_numbers(None, &two), Some(vec![1, 3]), "the kit's names say the pages");
        assert_eq!(page_numbers(Some(&json!("1-5")), &two), Some(vec![1, 3]), "pages that do not match the outputs are not trusted");
        assert_eq!(page_numbers(None, &outputs(&["first.png", "second.png"])), None);
        assert_eq!(numbered("out.png", 2), "out-2.png");
        assert_eq!(numbered("exports/Deck v1.jpg", 10), "exports/Deck v1-10.jpg");
        assert_eq!(numbered("exports/plain", 1), "exports/plain-1");
        assert!(one_picture("png") && one_picture("jpg") && !one_picture("pdf"));
    }

    /// Files other than a page's picture (a song's stems) are named from `to` and what tells the
    /// outputs apart in the names the kit suggests; a name never leaves the folder of `to`.
    #[test]
    fn several_files_are_named_from_to_and_what_tells_them_apart() {
        let named = |to: &str, document: &str, names: &[&str]| named_apart(to, document, names);
        assert_eq!(
            named("out/mix.wav", "songs/Song.kmusic", &["Song - Drums.wav", "Song - Bass.wav"]),
            ["out/mix - Drums.wav", "out/mix - Bass.wav"]
        );
        assert_eq!(named("mix.wav", "a.kmusic", &["Night Drive-Drums.wav", "Night Drive-Bass.wav"]), ["mix-Drums.wav", "mix-Bass.wav"]);
        assert_eq!(named("mix.wav", "a.kmusic", &["Drums.wav", "Dry Vox.wav"]), ["mix-Drums.wav", "mix-Dry Vox.wav"]);
        assert_eq!(named("mix.wav", "a.kmusic", &["Take 1.wav", "Take 10.wav"]), ["mix 1.wav", "mix 10.wav"]);
        assert_eq!(named("mix.wav", "Song.kmusic", &["Song.wav", "Song.mid"]), ["mix.wav", "mix.mid"], "each keeps its extension");
        assert_eq!(named("mix.wav", "a.kmusic", &["Drums", "", "Bass.wav"]), ["mix-Drums.wav", "mix-2.wav", "mix-Bass.wav"]);
        assert_eq!(named("out/mix.wav", "a.kmusic", &["../../etc/a.wav", "..\\b.wav"]), ["out/mix-a.wav", "out/mix-b.wav"]);
        assert_eq!(
            named("mix.wav", "a.kmusic", &["\u{9f13}\u{7ec4}.wav", "\u{9f13}\u{58f0}.wav"]),
            ["mix-\u{9f13}\u{7ec4}.wav", "mix-\u{9f13}\u{58f0}.wav"]
        );
    }

    /// Every byte an output's `size` names is taken before anything is written; the pages of a
    /// picture format keep their names, and one output is the file `to`.
    #[tokio::test]
    async fn outputs_are_taken_in_chunks_up_to_their_size() {
        let params = |format: &str| Map::from_iter([("format".to_owned(), json!(format))]);
        let taking = async |format: &str, outputs: Value, chunks: &[&str]| {
            let mut left = chunks.iter().map(|chunk| base64::engine::general_purpose::STANDARD.encode(chunk));
            let outputs = outputs.as_array().cloned().unwrap_or_default();
            take(&DESIGN, &params(format), &outputs, |_| std::future::ready(left.next().ok_or_else(|| KitToolError::invalid("no more")))).await
        };
        let output = |name: &str, size: u64| json!({ "id": name, "suggestedName": name, "size": size });
        let one = taking("wav", json!([output("a.wav", 5)]), &["abc", "de"]).await;
        assert!(matches!(one, Ok(Files::One(bytes)) if bytes == b"abcde"));
        assert!(matches!(taking("wav", json!([output("a.wav", 0)]), &[""]).await, Ok(Files::One(bytes)) if bytes.is_empty()));
        let pages = taking("png", json!([output("Deck 1.png", 1), output("Deck 3.png", 1)]), &["a", "b"]).await;
        assert!(matches!(pages, Ok(Files::Pages(pages)) if pages == [(1, b"a".to_vec()), (3, b"b".to_vec())]));
        let stems = taking("wav", json!([output("Take 1.wav", 1), output("Take 3.wav", 1)]), &["a", "b"]).await;
        assert!(matches!(stems, Ok(Files::Several(files)) if files.len() == 2), "a number is a page only in a picture's name");
        for (size, chunks) in [(5, ["abc", ""]), (2, ["abc", ""])] {
            let error = taking("wav", json!([output("a.wav", size)]), &chunks).await.err().map(|error| error.message).unwrap_or_default();
            assert!(error.contains("nothing was written"), "{error}");
        }
        assert!(taking("wav", json!([]), &[]).await.is_err(), "an export of no file is not one");
        assert!(taking("wav", json!([{ "id": "a" }]), &[]).await.is_err());
    }

    #[test]
    fn an_existing_file_is_never_replaced() {
        let taken = ["out/Screen.png", "out/Screen 2.png"];
        let free = |to: &str| free_name(to, |candidate| taken.contains(&candidate));
        assert_eq!(free("out/Other.png"), "out/Other.png");
        assert_eq!(free("out/Screen.png"), "out/Screen 3.png");
    }
}

#[cfg(test)]
mod comp_tests {
    use super::*;

    #[test]
    #[allow(clippy::unwrap_used)]
    fn workspace_cues_keep_their_timing_and_respect_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let kits = KitManager::new(Some(folder.clone()), Vec::new());
        let sample = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\x01\0";
        std::fs::write(folder.join("voice.wav"), sample).unwrap();
        std::fs::write(folder.join(".hidden.wav"), sample).unwrap();
        std::fs::write(folder.join("wrong.wav"), b"invalid").unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(sample);
        let mut params = Map::from_iter([("audio".into(), json!([{"frame":7,"gain":0.25,"path":"voice.wav"},{"frame":11,"wav":encoded}]))]);
        scene_audio(&kits, &mut params).unwrap();
        assert_eq!(params.get("audio"), Some(&json!([{"frame":7,"gain":0.25,"wav":encoded},{"frame":11,"wav":encoded}])));
        for cue in
            [json!({"path":"../voice.wav"}), json!({"path":".hidden.wav"}), json!({"path":"wrong.wav"}), json!({"path":"voice.wav","wav":encoded})]
        {
            params.insert("audio".into(), json!([cue]));
            assert!(scene_audio(&kits, &mut params).is_err());
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn soundtrack_paths_are_local_and_do_not_reach_the_kit() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let kits = KitManager::new(Some(folder.clone()), Vec::new());
        std::fs::write(folder.join("song.flac"), b"hello").unwrap();
        let mut options = Map::from_iter([("audio".into(), json!([{"at":1.5, "path":"song.flac", "loop":true}]))]);
        resolve_audio(&kits, &mut options, false).unwrap();
        assert_eq!(options.get("audio"), Some(&json!([{"at":1.5, "data":"aGVsbG8=", "name":"audio.flac", "loop":true}])));
        for cue in [
            json!({"path":"../song.flac"}),
            json!({"path":"song.flac","data":"aA=="}),
            json!({"path":"song.flac","name":"a.mp3"}),
            json!({"path":"."}),
        ] {
            options.insert("audio".into(), json!([cue]));
            assert!(resolve_audio(&kits, &mut options, false).is_err());
        }
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn soundtrack_paths_preserve_absolute_frames_and_strip_private_names() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let kits = KitManager::new(Some(folder.clone()), Vec::new());
        std::fs::write(folder.join("take.flac"), b"fLaC").unwrap();
        let mut params = Map::from_iter([("audio".into(), json!([{"frame":-7,"path":"take.flac","fadeIn":0.1}]))]);
        scene_audio(&kits, &mut params).unwrap();
        assert_eq!(params.get("audio"), Some(&json!([{"frame":-7,"name":"audio.flac","data":"ZkxhQw==","fadeIn":0.1}])));
        for cue in [json!({"path":"take.flac","data":"a"}), json!({"wav":"a","data":"b"}), json!({"path":"../take.flac"})] {
            params.insert("audio".into(), json!([cue]));
            assert!(scene_audio(&kits, &mut params).is_err());
        }
    }

    #[test]
    fn unified_movie_export_keeps_unsaved_edits_live() {
        for id in ["kit.film", "kit.motion", "kit.slide", "kit.scene", "kit.photo"] {
            assert!(native_movie(id, "mp4", false));
            assert!(!native_movie(id, "mp4", true));
            assert!(!native_movie(id, "png", false));
        }
        assert!(native_movie("kit.motion", "webm", false));
        assert!(!native_movie("kit.slide", "webm", false));
    }

    #[test]
    fn a_native_movie_export_names_the_editors_composition() {
        // A DeepSeek Harness real-model run (2026-12-02) lost the connection here on every export.
        let params = Map::from_iter([("format".to_owned(), json!("mp4"))]);
        let aimed = on_comp(params, json!(3));
        assert_eq!(aimed.get("comp"), Some(&json!(3)));
        assert_eq!(aimed.get("format"), Some(&json!("mp4")));
    }
}
