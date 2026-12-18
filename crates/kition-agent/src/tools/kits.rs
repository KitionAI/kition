//! Kit tools for Kition's agent: `<prefix>_inspect`, `<prefix>_commands`, and `<prefix>_run` for
//! every kit (KHP A3), its draft tools, and the object-model tools
//! `<prefix>_query` and `<prefix>_batch`. The tools themselves live in `kition_kits::tools`, shared
//! with the MCP server other harnesses use; this adapts them to the agent's catalog and turns.

use base64::Engine as _;
use kition_ai::engine::MessagePart;
use kition_kits::KitDefinition;
use kition_kits::tools::{self as kit_tools, CallOptions, KitToolOutput};
use serde_json::Value;

use crate::catalog::{READ_ONLY, ToolDef, WORKSPACE_WRITE};
use crate::run::{Run, ToolError, ToolOutput, ToolResult};

pub use kit_tools::{Action, label, linked_file_prompt, parse};

/// The tool that opens a workspace file in its kit's editor, where the kit tools reach it
/// (`context::show_document`; the kits' refusal of a closed file names it).
pub const SHOW: &str = crate::context::SHOW;

/// Every known kit's tools (`kition_kits::definitions::known`), and [`SHOW`] when there is one.
pub fn tool_defs() -> Vec<ToolDef> {
    let specs = kit_tools::specs();
    let any = !specs.is_empty();
    specs
        .into_iter()
        .map(|spec| ToolDef {
            name: spec.name,
            description: spec.description,
            category: if spec.writes { "artifact" } else { "context" }.into(),
            input_schema: Some(spec.input_schema),
            permission: if spec.writes {
                WORKSPACE_WRITE
            } else {
                READ_ONLY
            }
            .into(),
            ..ToolDef::default()
        })
        .chain(any.then(|| ToolDef {
            name: SHOW.into(),
            description: "Opens a workspace file in Kition, in its kit's editor, and answers once \
                it is open. The kit tools work only on a file open in Kition, so call this before \
                them on a file that is not open (one the person names, or one you made)."
                .into(),
            category: "context".into(),
            input_schema: Some(serde_json::json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "The file's path in the workspace folder." } },
                "required": ["path"],
                "additionalProperties": false,
            })),
            permission: READ_ONLY.into(),
            ..ToolDef::default()
        }))
        .collect()
}

/// The kit tools offered this turn: those of the kits installed in this runtime, and, when the
/// runtime shows kits in editors (`KitManager::with_editors`, Kition Desktop), those of every kit
/// that run on a file open in its editor; with them, [`SHOW`], which opens a file there.
pub fn offered(run: &Run) -> Vec<String> {
    run.agent
        .kits()
        .map(|kits| {
            let mut names: Vec<String> = kit_tools::installed(kits)
                .into_iter()
                .map(|spec| spec.name)
                .collect();
            if kits.editors() && !names.is_empty() {
                names.push(SHOW.to_owned());
            }
            names
        })
        .unwrap_or_default()
}

/// Runs [`SHOW`]: asks the window to open the file and waits until its kit editor has it.
pub async fn show(run: &Run, input: &Value) -> ToolResult {
    let answer = crate::context::show_document(&run.agent, input).await;
    let text = answer["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if answer["isError"] == true {
        return Err(ToolError {
            summary: text.clone(),
            output: Some(answer["structuredContent"].clone()),
            message: text,
        });
    }
    Ok(ToolOutput::new(text, answer["structuredContent"].clone()))
}

/// The kit tools to leave out this turn: those [`offered`] does not name.
pub fn unavailable(run: &Run) -> Vec<String> {
    let offered = offered(run);
    tool_defs()
        .into_iter()
        .map(|tool| tool.name)
        .filter(|name| !offered.iter().any(|offered| offered == name))
        .collect()
}

fn follow_up(output: &KitToolOutput) -> Vec<MessagePart> {
    output
        .previews
        .iter()
        .flat_map(|preview| {
            [
                MessagePart {
                    kind: "text".into(),
                    text: preview.caption.clone(),
                    ..MessagePart::default()
                },
                MessagePart {
                    kind: "image_url".into(),
                    image_url: format!(
                        "data:image/png;base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(&preview.png)
                    ),
                    ..MessagePart::default()
                },
            ]
        })
        .collect()
}

/// Runs a kit tool for the agent.
pub async fn call(run: &Run, kit: &KitDefinition, name: &str, input: &Value) -> ToolResult {
    let kits = run
        .agent
        .kits()
        .ok_or_else(|| format!("{} is not available in this runtime", kit.name))?;
    // The guard and the basis requirement stay at the kits' MCP server defaults.
    let options = CallOptions {
        draft: run.kit_edit_mode == "draft",
        ..CallOptions::default()
    };
    match kit_tools::call_with(kits, name, input, options).await {
        Some(Ok(output)) => Ok(ToolOutput {
            follow_up: follow_up(&output),
            ..ToolOutput::new(output.summary, output.output)
        }),
        // The model sees what was done and the structured error (`error.code`, `error.index`).
        Some(Err(error)) => Err(ToolError {
            summary: error.message.clone(),
            output: Some(error.structured()),
            message: error.message,
        }),
        None => Err(format!("`{name}` is not a kit tool").into()),
    }
}
