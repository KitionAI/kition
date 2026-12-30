// Copied from kition-sdk crates/kition-kits/src/tools/media.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Standalone file operations provided by Motion's native kit.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{ErrorCode, KitToolError, KitToolOutput, KitToolResult, KitToolSpec, time};
use kition_kit_process_protocol::types::Origin;

use crate::{Caller, DocumentView, KitManager};

/// The host feature the media tool's commands run as (`originLabel` with origin `system`).
const MEDIA_LABEL: &str = "media";

pub(super) const TOOL: &str = "motion_media";

/// Each command of the tool, the Motion command it runs, and that command's parameter for the
/// source: what it reads is a `file`, except the footage a montage is cut from and the list of
/// files joined into one.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("analyze", "footage.analyze", "footage"),
    ("probe", "media.probe", "file"),
    ("frame", "media.contactSheet", "file"),
    ("contact-sheet", "media.contactSheet", "file"),
    ("audio-report", "media.audioReport", "file"),
    ("decode-audio", "media.decodeAudio", "file"),
    ("cuts-on-beat", "media.cutsOnBeat", "file"),
    ("transcode", "media.transcode", "file"),
    ("remux", "media.remux", "file"),
    ("trim", "media.trim", "file"),
    ("concat", "media.concat", "files"),
];

pub(super) fn native(command: &str) -> bool {
    // Project footage analysis follows the active composition and its interpretation.
    command.starts_with("media.") && COMMANDS.iter().any(|(_, id, _)| *id == command)
}

pub(super) fn spec() -> KitToolSpec {
    KitToolSpec {
        name: TOOL.into(),
        description: "Use native Motion to inspect or transform workspace media without a project. Analyze reports timed visual cues and palette for writing captions. Every time is in seconds, given and answered. For frame use params.time and omit width for source resolution. For concat give subsequent files in params.files in playback order. Specify output to write PNG, WAV, movie or JSON to a new workspace file.".into(),
        input_schema: json!({"type":"object","additionalProperties":false,"required":["command","file"],"properties":{
            "command":{"type":"string","enum":COMMANDS.iter().map(|c| c.0).collect::<Vec<_>>()},
            "file":{"type":"string","description":"Workspace-relative source file or first concat input."},
            "output":{"type":"string","description":"Destination path. Its extension selects the output format for transforms."},
            "params":{"type":"object","description":"Motion parameters such as time, times, start, end (seconds), width, format or files."}
        }}),
        writes: true,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    command: String,
    file: String,
    output: Option<String>,
    #[serde(default)]
    params: Map<String, Value>,
}

fn failed(error: impl std::fmt::Display) -> KitToolError {
    KitToolError::new(ErrorCode::Failed, error.to_string())
}

/// The CLI accepts local filesystem paths explicitly supplied by its caller.
pub async fn local(kits: &KitManager, input: &Value) -> KitToolResult {
    let local = |path: &str| Ok(PathBuf::from(path));
    run(kits, input, local, local).await
}

/// Every file argument from the MCP client goes through the workspace's path checks, and none is read that the
/// host lets no agent have opened ([`KitManager::with_refused_files`]).
pub(super) async fn workspace(kits: &KitManager, input: &Value) -> KitToolResult {
    let resolve = |path: &str| Ok(kits.resolve(path)?);
    let read = |path: &str| {
        kits.refuse_to_agent(path)?;
        resolve(path)
    };
    run(kits, input, read, resolve).await
}

/// One of the tool's commands on its scratch project, run as the tool (the host's feature
/// `media`, origin `system` on the host's connection), never as the agent: a kit may close
/// `media.*` to agents' runs while this tool still works.
async fn execute(kits: &KitManager, project: &DocumentView, id: &str, params: Map<String, Value>) -> Result<Value, KitToolError> {
    let run = kits.execute_as(Caller::User, Origin::System, Some(MEDIA_LABEL), project.kit_id, &project.document_id, id, params).await?;
    run.result.filter(Value::is_object).ok_or_else(|| failed(format!("{id} returned no result")))
}

/// The frame rate `media.probe` answers as a decimal number, as commands take one (`{numerator,
/// denominator}`): 29.97 is 30000 frames in 1001 seconds, as are its like (23.976, 59.94).
fn exact_rate(rate: f64) -> Value {
    let near = |rate: f64| (rate - rate.round()).abs() < 1e-3;
    let (numerator, denominator) = match rate {
        whole if near(whole) => (whole.round(), 1),
        ntsc if near(ntsc * 1.001) => ((ntsc * 1.001).round() * 1000.0, 1001),
        other => ((other * 1000.0).round(), 1000),
    };
    json!({ "numerator": (numerator as u64).max(1), "denominator": denominator })
}

/// Motion limits the size of a contact-sheet tile. A source larger than a tile can still
/// be exported as a PNG from a composition at its original dimensions and frame rate. Its times
/// are Motion's ticks.
async fn source_frame(kits: &KitManager, project: &DocumentView, mut params: Map<String, Value>) -> Result<Value, KitToolError> {
    let file = params["file"].clone();
    let probe = execute(kits, project, "media.probe", Map::from_iter([("file".into(), file.clone())])).await?;
    let video = &probe["video"];
    let width = video["width"].as_u64().ok_or_else(|| failed("The source has no video width."))?;
    let height = video["height"].as_u64().ok_or_else(|| failed("The source has no video height."))?;
    let time = params["times"][0].clone();
    let fits_tile = (16..=1920).contains(&width) && width.saturating_mul(height) <= 4_194_304;
    params.insert("width".into(), if fits_tile { json!(width) } else { json!(16) });
    let mut answer = execute(kits, project, "media.contactSheet", params).await?;
    if answer["width"] == width && answer["height"] == height {
        return Ok(answer);
    }

    // Contact sheets use display aspect. Export the original raster for non-square pixels
    // and for sources that exceed the contact sheet's tile limits. The steps are in the form
    // `motion_commands` lists, as every step of the tools is.
    let comp = project.details.get("comps").and_then(|comps| comps[0].get("id")).cloned();
    let comp = comp.ok_or_else(|| failed("The project has no composition."))?;
    let settings = Map::from_iter([
        ("id".into(), comp.clone()),
        ("width".into(), json!(width)),
        ("height".into(), json!(height)),
        ("frameRate".into(), exact_rate(video["frameRate"].as_f64().unwrap_or(30.0))),
        ("duration".into(), probe["duration"].clone()),
    ]);
    execute(kits, project, "comp.settings", settings).await?;
    let imported = execute(kits, project, "file.import", Map::from_iter([("path".into(), file)])).await?;
    if let Some(error) = imported["errors"].get(0) {
        return Err(failed(format!("Could not import the frame source: {error}")));
    }
    let layer = Map::from_iter([("comp".into(), comp), ("kind".into(), json!("item")), ("item".into(), imported["ids"][0].clone())]);
    execute(kits, project, "layer.add", layer).await?;
    let mut frame = execute(kits, project, "file.export", Map::from_iter([("format".into(), json!("png")), ("time".into(), time)])).await?;
    if frame["width"] != width || frame["height"] != height || !frame["data"].is_string() {
        return Err(failed("Motion did not export a PNG at the source dimensions."));
    }
    answer["png"] = frame["data"].take();
    answer["width"] = frame["width"].take();
    answer["height"] = frame["height"].take();
    Ok(answer)
}

/// Runs the command `input` names on its sources, each where `read` says it is, and writes where `resolve` says.
async fn run(
    kits: &KitManager,
    input: &Value,
    read: impl Fn(&str) -> Result<PathBuf, KitToolError>,
    resolve: impl Fn(&str) -> Result<PathBuf, KitToolError>,
) -> KitToolResult {
    let Request { command, file, output, mut params } = serde_json::from_value(input.clone()).map_err(|e| KitToolError::invalid(e.to_string()))?;
    let (_, id, source) =
        *COMMANDS.iter().find(|(name, ..)| *name == command).ok_or_else(|| KitToolError::invalid(format!("unknown media command {command}")))?;
    if !kits.statuses().iter().any(|kit| kit.id == "kit.motion" && kit.installed) {
        return Err(KitToolError::new(ErrorCode::Unavailable, "Install the Motion kit with 'kition kit install motion'."));
    }
    if command != "concat" && [source, "file", "files"].iter().any(|name| params.contains_key(*name)) || params.contains_key("file") {
        return Err(KitToolError::invalid("Name the source in file. Only concat accepts additional params.files."));
    }
    let mut sources = vec![file.clone()];
    if command == "concat" {
        let extra: Vec<String> = serde_json::from_value(params.remove("files").unwrap_or(Value::Null))
            .map_err(|_| KitToolError::invalid("concat needs additional paths in params.files"))?;
        if extra.is_empty() {
            return Err(KitToolError::invalid("concat needs at least two inputs"));
        }
        sources.extend(extra);
    }
    if command == "analyze" {
        params.entry("compact").or_insert(json!(true));
    }
    if command == "frame" {
        let time = params.remove("time").unwrap_or(json!(0));
        if time.as_f64().is_none_or(|time| time < 0.) {
            return Err(KitToolError::invalid("time must be a nonnegative number of seconds"));
        }
        params.insert("times".into(), json!([time]));
        params.insert("columns".into(), json!(1));
    }
    let binary_field = match id {
        "media.contactSheet" => Some("png"),
        "footage.analyze" | "media.audioReport" | "media.probe" | "media.cutsOnBeat" => None,
        _ => Some("data"),
    };
    let destination = output.as_deref().map(&resolve).transpose()?;
    if let Some(path) = &destination {
        if path.exists() {
            return Err(KitToolError::invalid(format!("{} already exists; give a new output path", path.display())));
        }
        let extension = path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
        let expected = match (id, binary_field) {
            (_, None) => "json",
            (_, Some("png")) => "png",
            ("media.decodeAudio", _) => "wav",
            _ => {
                if !matches!(extension.as_str(), "mp4" | "mov" | "webm" | "wav") {
                    return Err(KitToolError::invalid("use a .mp4, .mov, .webm or .wav output"));
                }
                params.entry("format").or_insert_with(|| json!(extension)).as_str().unwrap_or_default()
            }
        };
        if expected != extension {
            return Err(KitToolError::invalid(format!("use .{expected} for this output")));
        }
    }
    let files = sources.iter().map(|name| read(name)).collect::<Result<Vec<_>, _>>()?;
    let dir = tempfile::tempdir().map_err(failed)?;
    let mut staged = Vec::with_capacity(sources.len());
    for (i, (name, src)) in sources.iter().zip(files).enumerate() {
        if !src.is_file() {
            return Err(KitToolError::invalid(format!("{name} is not a regular file")));
        }
        let mut name_in_kit = PathBuf::from(format!("input-{i}"));
        if let Some(extension) = src.extension() {
            name_in_kit.set_extension(extension);
        }
        let relative = name_in_kit.into_os_string().into_string().map_err(|_| KitToolError::invalid("invalid source file extension"))?;
        fs::copy(&src, dir.path().join(&relative)).map_err(|error| failed(format!("could not stage {name}: {error}")))?;
        staged.push(relative);
    }
    params.insert(source.into(), if command == "concat" { json!(staged) } else { json!(staged[0]) });

    let scratch = kits.in_workspace(dir.path().to_path_buf());
    let result = async {
        let project = scratch.create_at(Caller::User, "Media.kmotion", Map::new()).await?;
        // The tool's caller writes and reads times in seconds, Motion ticks (V2): converted by what
        // the command declares, as a run's steps are.
        let listed = scratch.commands(Caller::User, project.kit_id, Some(&project.document_id), None).await?;
        let declared = listed.into_iter().find(|listed| listed.id == id);
        let mut params = Value::Object(params);
        if let Some(declared) = &declared {
            time::ticks_in(&declared.params, &mut params, "/params", "params")
                .map_err(|why| KitToolError::invalid(format!("{why}. Nothing was run.")))?;
        }
        let params = params.as_object_mut().map(std::mem::take).unwrap_or_default();
        let mut answer = if command == "frame" && !params.contains_key("width") {
            source_frame(&scratch, &project, params).await?
        } else {
            execute(&scratch, &project, id, params).await?
        };
        if let Some(schema) = declared.and_then(|declared| declared.output) {
            time::seconds_out(&schema, &mut answer);
        }
        Ok::<_, KitToolError>(answer)
    }
    .await;
    scratch.shutdown().await;
    let mut answer = result?;
    if command == "analyze" {
        answer["footage"] = json!(file);
    }
    if answer.get("file").is_some() {
        answer["file"] = json!(file);
    }
    if answer.get("files").is_some() {
        answer["files"] = json!(sources);
    }
    if let Some(output) = output {
        // A workspace link may have changed while the native codec was running.
        let path = resolve(&output)?;
        if destination.as_ref() != Some(&path) {
            return Err(KitToolError::invalid("output path changed during processing"));
        }
        let bytes = match binary_field {
            Some(field) => {
                let encoded = answer.as_object_mut().and_then(|o| o.remove(field)).ok_or_else(|| failed(format!("{id} returned no {field}")))?;
                STANDARD.decode(encoded.as_str().ok_or_else(|| failed(format!("{field} is not base64")))?).map_err(failed)?
            }
            None => serde_json::to_vec_pretty(&answer).map_err(failed)?,
        };
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(failed)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(failed)?;
        temp.write_all(&bytes).map_err(failed)?;
        temp.persist_noclobber(path).map_err(failed)?;
        answer["output"] = json!(output);
        answer["bytes"] = json!(bytes.len());
    }
    Ok(KitToolOutput::new(format!("Ran {command} on {file}."), answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decimal_frame_rate_is_written_as_the_fraction_it_stands_for() {
        for (rate, numerator, denominator) in [
            (30.0, 30, 1),
            (30_000.0 / 1001.0, 30_000, 1001),
            (29.97, 30_000, 1001),
            (24_000.0 / 1001.0, 24_000, 1001),
            (59.94, 60_000, 1001),
            (12.5, 12_500, 1000),
        ] {
            assert_eq!(exact_rate(rate), json!({ "numerator": numerator, "denominator": denominator }), "{rate}");
        }
    }
}
