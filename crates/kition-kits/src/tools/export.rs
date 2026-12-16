// Copied from kition-sdk crates/kition-kits/src/tools/export.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `<prefix>_export` (KHP A41): writes the document to a new file in one of the formats the kit
//! exports, through its engine's export command ([`KitExport`]). The command answers the file
//! as base64 in the field the kit names and never writes a file itself; Kition writes it, as a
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
use crate::drafts;
use crate::manager::{Caller, FileWrite, KitDefinition, KitExport, KitManager};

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
pub(super) fn free_name(to: &str, taken: impl Fn(&str) -> bool) -> String {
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
    if !explicit && let Some(answer) = own_format(kits, kit, &path, input).await? {
        return Ok(answer);
    }
    let Some(export) = &kit.agent.export else {
        return Err(KitToolError::new(ErrorCode::Unsupported, format!("{} cannot export files for the agent", short(kit))));
    };
    let (format, to) = target(input, export)?;
    let params = params(export, &format, input.get("options"))?;
    let step = json!([{ "command": export.command, "params": params }]);
    let (bytes, live_editor, from_draft) = if reads_headless_draft(kits, kit, &path, draft, explicit).await {
        let id = drafts::document(kits, kit, &path, false).await?;
        let executed = kits.execute(Caller::Agent, kit.id, &id, export.command, params).await?;
        (decode(export, executed.result.as_ref())?, false, true)
    } else if draft && !kits.headless_drafts() && (live(kits, kit, &path).await.is_some() || explicit) {
        let document = draft_editor(kits, kit, &path).await?;
        let answer = kits
            .bridge()
            .call(&document, "run", json!({ "steps": step, "save": false, "draft": true }))
            .await
            .map_err(|error| KitToolError::from(error).context(&format!("on the draft in the open {} editor: ", short(kit))))?;
        (decode(export, first_result(&answer))?, true, true)
    } else if let Some(document) = live(kits, kit, &path).await {
        // A saved movie can be encoded by the native kit. Preserve the composition selected in the
        // editor, including when the file contains several. Drafts and unsaved edits stay live, and
        // so does every export of a kit whose headless executable is not here.
        let native = if kit.id == "kit.motion" && matches!(format.as_str(), "mp4" | "webm") && !document.dirty && kits.has_executable(kit.id) {
            let view = kits.open(Caller::Agent, &path).await?;
            if view.dirty || view.conflict {
                None
            } else {
                let comp = if let Some(comp) = params.get("comp") {
                    Some(comp.clone())
                } else {
                    let inspect_comp = json!({"steps":[{"command":"comp.info","params":{}}],"save":false});
                    kits.bridge().call(&document, "run", inspect_comp).await.ok().and_then(|answer| first_result(&answer)?.get("id").cloned())
                };
                comp.map(|comp| (view, comp))
            }
        } else {
            None
        };
        if let Some((view, comp)) = native {
            let executed = kits.execute(Caller::Agent, view.kit_id, &view.document_id, export.command, on_comp(params, comp)).await?;
            (decode(export, executed.result.as_ref())?, false, false)
        } else {
            let answer = kits
                .bridge()
                .call(&document, "run", json!({ "steps": step, "save": false }))
                .await
                .map_err(|error| KitToolError::from(error).context(&format!("in the open {} editor: ", short(kit))))?;
            (decode(export, first_result(&answer))?, true, false)
        }
    } else {
        let view = kits.open(Caller::Agent, &path).await?;
        let executed = kits.execute(Caller::Agent, view.kit_id, &view.document_id, export.command, params).await?;
        (decode(export, executed.result.as_ref())?, false, false)
    };
    let written = free_name(&to, |candidate| kits.resolve(candidate).is_ok_and(|real| real.exists()));
    kits.write_file(&written, &bytes, FileWrite::New)?;
    let what = if from_draft { format!("your draft of `{path}`") } else { format!("`{path}`") };
    Ok(KitToolOutput::new(
        format!("Exported {what} as {} to `{written}` ({} bytes).", format.to_ascii_uppercase(), bytes.len()),
        json!({
            "files": [{ "path": written, "version": drafts::sha256(&bytes), "created": true }],
            "format": format,
            "bytes": bytes.len(),
            "live": live_editor,
            "draft": from_draft,
        }),
    ))
}

/// An export to the format the file already is (`Deck.pptx` as pptx, `report.docx` as docx): the
/// file itself is the export. Without `to`, or with `to` naming the file, the answer says so and
/// writes nothing; another `to` gets a copy of the file as it is on disk, under the next free name
/// (a new file never replaces one). The copy is refused while the document holds edits its file
/// does not have yet. `None` when the asked format is another than the file's.
async fn own_format(kits: &KitManager, kit: &KitDefinition, path: &str, input: &Value) -> Result<Option<KitToolOutput>, KitToolError> {
    let own = path.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    let to = text_field(input, "to");
    let named = to.rsplit('/').next().unwrap_or(&to).rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    let asked = text_field(input, "format").trim_start_matches('.').to_ascii_lowercase();
    let format = if asked.is_empty() { named.clone().unwrap_or_default() } else { asked };
    if own.is_empty() || format != own || named.as_ref().is_some_and(|named| *named != own) {
        return Ok(None);
    }
    let file = kits.resolve(path)?;
    let to = if !to.is_empty() && named.is_none() { format!("{to}.{own}") } else { to };
    let same = to.is_empty() || kits.resolve(&to).is_ok_and(|other| other == file);
    let summary = |files: Value, text: String| KitToolOutput::new(text, json!({ "files": files, "format": own, "already": true }));
    if same {
        return Ok(Some(summary(
            json!([{ "path": path, "created": false }]),
            format!("`{path}` already is a .{own} file: it is the export, and nothing was written. Give the person `{path}`."),
        )));
    }
    let unsaved = match live(kits, kit, path).await {
        Some(document) => document.dirty,
        None => kits.held(Caller::Agent, path).await.is_some_and(|view| view.dirty),
    };
    if unsaved {
        return Err(KitToolError::invalid(format!(
            "`{path}` has edits its file does not have yet: save it first (run a step with `save`), then export again; nothing was written"
        )));
    }
    let bytes = std::fs::read(&file).map_err(|error| KitToolError::new(ErrorCode::Failed, format!("cannot read `{path}`: {error}")))?;
    let written = free_name(&to, |candidate| kits.resolve(candidate).is_ok_and(|real| real.exists()));
    kits.write_file(&written, &bytes, FileWrite::New)?;
    Ok(Some(summary(
        json!([{ "path": written, "version": drafts::sha256(&bytes), "created": true }]),
        format!("`{path}` already is a .{own} file: copied it as it is to `{written}` ({} bytes).", bytes.len()),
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
    fn a_native_movie_export_names_the_editors_composition() {
        // A DeepSeek Harness real-model run (2026-12-02) lost the connection here on every export.
        let params = Map::from_iter([("format".to_owned(), json!("mp4"))]);
        let aimed = on_comp(params, json!(3));
        assert_eq!(aimed.get("comp"), Some(&json!(3)));
        assert_eq!(aimed.get("format"), Some(&json!("mp4")));
    }
}
