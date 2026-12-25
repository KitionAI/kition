// Kition's own test, not a copy: scripts/sync-kit-host.mjs leaves it (kition-sdk's sdk_kits.rs tests the Note kit alone).
// kition_kits' error type is larger in this workspace than in kition-sdk (scripts/sync-kit-host.mjs).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The kits built on the Kition SDK, through the runtime's kit manager as the agent uses them:
//! open a real file, find commands, run one, save, and render a preview, each over the Kit
//! Protocol to the kit's own headless executable (`kition-<kit>`, from `kition-headless`).
//!
//! Each kit is tested when its executable is found: `KITION_KIT_<KIT>_BINARY`, or a debug build
//! in the sibling kit checkout (`../kition-<kit>/target/debug/kition-<kit>`). Otherwise it is skipped,
//! and so is a sibling build older than its fixture: the fixture changed with the kit Kition pins,
//! and a build from before may not read it.
//! With `KITION_REQUIRE_KITS=1` a kit that is not found, or only as such an older build, fails the
//! test instead: CI sets it after fetching the pinned kits' executables (`.github/workflows/ci.yml`).

use std::path::{Path, PathBuf};

use kition_kits::{Caller, KitDefinition, KitManager};
use kition_resources::{Fetches, Folder, LockedFile, Source};
use serde_json::{Map, Value, json};

struct Case {
    kit: &'static str,
    fixture: &'static str,
    command: &'static str,
    params: fn() -> Value,
    /// A command that names a file, which the agent must not be able to run.
    file_command: (&'static str, fn() -> Value),
}

/// The files Kition ships with its kits (their fonts), as `scripts/fetch-kits.mjs` lays them out in
/// `public/kits/resources/`: a kit that needs another one fails its test, naming the file.
struct Shipped;

impl Source for Shipped {
    fn get(&self, from: &str, files: &[LockedFile], into: &Path, _checked: &dyn Fn(&LockedFile, &Path) -> bool) -> Result<(), String> {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/kits/resources");
        for file in files {
            let at = shipped.join(file.name());
            std::fs::copy(&at, into.join(&file.sha256)).map_err(|err| format!("{} of {from}: {}: {err}", file.path, at.display()))?;
        }
        Ok(())
    }
}

/// The kit `kit` in `workspace`, as a program that starts kits has it: the kit gets the files its
/// package's `resources.lock.json` lists.
fn manager(workspace: &Path, kit: &'static KitDefinition, executable: PathBuf) -> KitManager {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kit-resources");
    let fetches = Fetches::new(Folder::new(folder.join("resources")), folder.join("tmp"), Shipped);
    KitManager::new(Some(workspace.to_path_buf()), vec![(kit, Some(executable))]).with_resources(fetches)
}

const CASES: &[Case] = &[
    Case {
        kit: "kit.html",
        fixture: "Page.html",
        command: "file.setSource",
        params: || json!({ "source": "<!doctype html><body style=\"background:#5645d4\"><h1>Edited HTML</h1></body>" }),
        file_command: ("file.save", || json!({ "path": "elsewhere.html" })),
    },
    Case {
        kit: "kit.vector",
        fixture: "Drawing.kvector",
        command: "shape.ellipse",
        params: || json!({ "frame": { "x": 100, "y": 20, "width": 60, "height": 60 } }),
        file_command: ("file.save", || json!({ "path": "elsewhere.kvector" })),
    },
    Case {
        kit: "kit.motion",
        fixture: "Motion.kmotion",
        command: "layer.add",
        params: || json!({ "comp": "comp:1", "kind": "solid", "name": "Blue", "color": { "rgb": "#0000ff" }, "width": 32, "height": 36 }),
        file_command: ("file.saveAs", || json!({ "path": "elsewhere.kmotion" })),
    },
    Case {
        kit: "kit.layout",
        fixture: "Flyer.klayout",
        command: "frame.add",
        params: || json!({ "spread": "spread:5", "frame": { "x": 300, "y": 300, "width": 100, "height": 100 }, "content": "unassigned" }),
        file_command: ("file.saveACopy", || json!({ "path": "elsewhere.klayout" })),
    },
    Case {
        kit: "kit.film",
        fixture: "Edit.kfilm",
        command: "item.newColorMatte",
        // One second in the kit's ticks (254016000000 a second): this test calls the kit itself.
        params: || json!({ "color": { "rgb": "#0000ff" }, "duration": 254016000000_u64 }),
        file_command: ("file.saveAs", || json!({ "path": "elsewhere.kfilm" })),
    },
    Case {
        kit: "kit.cad",
        fixture: "Plan.dxf",
        command: "circle.add",
        params: || json!({ "center": { "x": 200, "y": 150 }, "radius": 40 }),
        file_command: ("file.saveAs", || json!({ "path": "elsewhere.dxf" })),
    },
    Case {
        kit: "kit.slide",
        fixture: "Slide.kslide",
        command: "drawing.insert",
        params: || json!({ "kind": "shape", "geometry": { "preset": "ellipse" }, "frame": { "x": 100, "y": 100, "width": 200, "height": 120 } }),
        file_command: ("file.saveAs", || json!({ "path": "elsewhere.kslide" })),
    },
    Case {
        kit: "kit.doc",
        fixture: "Letter.docx",
        command: "paragraph.insert",
        // para:18901ED8 is the fixture's one paragraph.
        params: || json!({ "after": "para:18901ED8", "text": "Hello" }),
        file_command: ("file.saveAs", || json!({ "path": "elsewhere.docx" })),
    },
    Case {
        kit: "kit.sheet",
        fixture: "Budget.xlsx",
        command: "range.setValues",
        params: || json!({ "range": "C2", "values": [[99]] }),
        file_command: ("file.saveAs", || json!({ "path": "elsewhere.xlsx" })),
    },
    Case {
        kit: "kit.pdf",
        fixture: "Report.pdf",
        command: "page.rotate",
        // page:p4 is the fixture's first page.
        params: || json!({ "degrees": 90, "pages": ["page:p4"] }),
        file_command: ("doc_save", || json!({ "path": "elsewhere.pdf" })),
    },
    Case {
        kit: "kit.table",
        fixture: "Tasks.ktable",
        command: "record.add",
        // The fixture's table and its Title field.
        params: || json!({ "table": "table:01a2817c-e6aa-70d4-bd97-c558b998ff75", "records": [{ "values": { "field:01a2817c-e6aa-70d4-bd97-c5597404dcfc": "Review the plan" } }] }),
        file_command: ("file.save", || json!({ "path": "elsewhere.ktable" })),
    },
    Case {
        kit: "kit.board",
        fixture: "Plan.kboard",
        command: "element.add",
        // The fixture's page.
        params: || json!({ "page": "page:01a2817c-e424-763c-bc70-b497964fb589", "elements": [{ "kind": "shape", "frame": { "x": 300, "y": 200, "width": 240, "height": 120 } }] }),
        file_command: ("file.save", || json!({ "path": "elsewhere.kboard" })),
    },
    Case {
        kit: "kit.note",
        fixture: "Notes.md",
        command: "text.replace",
        params: || json!({ "start": 0, "end": 0, "text": "# Agenda\n\n" }),
        file_command: ("file.save", || json!({ "path": "elsewhere.md" })),
    },
    Case {
        kit: "kit.scene",
        fixture: "Room.kscene",
        command: "mesh.add",
        params: || json!({ "shape": "uvSphere", "location": [2, 0, 1], "radius": 0.5 }),
        file_command: ("file.save", || json!({ "path": "elsewhere.kscene" })),
    },
    Case {
        kit: "kit.design",
        fixture: "Screen.kdesign",
        command: "node.add",
        params: || json!({ "kind": "rectangle", "parent": "page:1", "frame": { "x": 0, "y": 0, "width": 40, "height": 40 } }),
        file_command: ("file.save", || json!({ "path": "elsewhere.kdesign" })),
    },
];

/// A kit's executable to test, or why there is none.
enum Executable {
    Found(PathBuf),
    Missing,
    /// A sibling debug build made before its fixture last changed.
    Stale(PathBuf),
}

/// Skips what the test cannot run without a kit's executable, or fails when `KITION_REQUIRE_KITS=1`.
fn skip(message: String) {
    assert!(std::env::var_os("KITION_REQUIRE_KITS").is_none_or(|value| value != "1"), "{message} (KITION_REQUIRE_KITS=1)");
    eprintln!("skipped {message}");
}

/// `KITION_KIT_<NAME>_BINARY` for `kit.<name>`.
fn variable(id: &str) -> String {
    let (prefix, suffix) = kition_kits::definitions::EXECUTABLE_VARIABLE;
    format!("{prefix}{}{suffix}", id.trim_start_matches("kit.").to_ascii_uppercase())
}

fn binary(id: &str, fixture: &Path) -> Executable {
    if let Some(path) = std::env::var_os(variable(id)).filter(|value| !value.is_empty()) {
        return Executable::Found(PathBuf::from(path));
    }
    let name = id.trim_start_matches("kit.");
    let sibling = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(format!("kition-{name}/target/debug/kition-{name}{}", std::env::consts::EXE_SUFFIX));
    if !sibling.is_file() {
        Executable::Missing
    } else if older(&sibling, fixture) {
        Executable::Stale(sibling)
    } else {
        Executable::Found(sibling)
    }
}

/// The kit an executable was built from: the manifest beside it (`definitions::manifest_beside`).
fn definition(executable: &Path, id: &str) -> &'static KitDefinition {
    let Some(manifest) = kition_kits::definitions::manifest_beside(executable) else {
        panic!("{}: no kit.json above it names it", executable.display())
    };
    let kit = KitDefinition::from_manifest_text(&manifest).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(kit.id, id, "{} is {id}'s executable", executable.display());
    kition_kits::definitions::register([&kit]);
    kit
}

/// Whether `executable` was built before `fixture` last changed in this checkout.
fn older(executable: &Path, fixture: &Path) -> bool {
    let modified = |path: &Path| std::fs::metadata(path).and_then(|meta| meta.modified());
    matches!((modified(executable), modified(fixture)), (Ok(built), Ok(changed)) if built < changed)
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

#[tokio::test]
async fn the_agent_edits_files_of_every_sdk_kit_through_its_headless_executable() {
    let mut tested = Vec::new();
    for case in CASES {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(case.fixture);
        let executable = match binary(case.kit, &fixture) {
            Executable::Found(executable) => executable,
            Executable::Missing => {
                skip(format!(
                    "{}: build it (cargo build -p kition-{} in its repository) or set {}",
                    case.kit,
                    case.kit.trim_start_matches("kit."),
                    variable(case.kit)
                ));
                continue;
            }
            Executable::Stale(executable) => {
                skip(format!(
                    "{}: {} is older than its fixture; rebuild it (cargo build -p kition-{}) or set {}",
                    case.kit,
                    executable.display(),
                    case.kit.trim_start_matches("kit."),
                    variable(case.kit)
                ));
                continue;
            }
        };
        let kit = definition(&executable, case.kit);
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::fs::create_dir_all(dir.path().join("work")).unwrap_or_else(|err| panic!("{err}"));
        let original = std::fs::read(&fixture).unwrap_or_else(|err| panic!("{}: {err}", fixture.display()));
        std::fs::write(dir.path().join("work").join(case.fixture), &original).unwrap_or_else(|err| panic!("{err}"));
        let kits = manager(dir.path(), kit, executable);
        let path = format!("work/{}", case.fixture);

        let opened = kits.open(Caller::Agent, &path).await.unwrap_or_else(|err| panic!("{}: open: {err}", kit.id));
        assert_eq!(opened.kit_id, kit.id);
        assert!(!opened.dirty);

        let found = kits
            .commands(Caller::Agent, kit.id, Some(&opened.document_id), Some(case.command))
            .await
            .unwrap_or_else(|err| panic!("{}: commands: {err}", kit.id));
        assert!(found.iter().any(|command| command.id == case.command), "{}: {} is listed", kit.id, case.command);
        let (file_command, file_params) = case.file_command;
        let listed = kits.commands(Caller::Agent, kit.id, Some(&opened.document_id), None).await.unwrap_or_else(|err| panic!("{err}"));
        assert!(!listed.iter().any(|command| command.id == file_command), "{}: {file_command} names a file and is not offered", kit.id);
        assert!(
            kits.execute(Caller::Agent, kit.id, &opened.document_id, file_command, object(file_params())).await.is_err(),
            "{}: {file_command} is refused",
            kit.id
        );

        let executed = kits
            .execute(Caller::Agent, kit.id, &opened.document_id, case.command, object((case.params)()))
            .await
            .unwrap_or_else(|err| panic!("{}: execute: {err}", kit.id));
        assert!(executed.changed && executed.document.as_ref().unwrap().dirty, "{}: the edit changed the document", kit.id);

        let saved = kits.save(Caller::Agent, kit.id, &opened.document_id).await.unwrap_or_else(|err| panic!("{}: save: {err}", kit.id));
        assert!(!saved.dirty);
        let written = std::fs::read(dir.path().join(&path)).unwrap_or_else(|err| panic!("{err}"));
        assert_ne!(written, original, "{}: the file on disk changed", kit.id);
        assert!(!dir.path().join("work").join(format!("elsewhere.{}", kit.extensions[0])).exists());

        let png = kits.preview(kit.id, &saved.document_id, 256).await.unwrap_or_else(|err| panic!("{}: preview: {err}", kit.id));
        assert_eq!(&png[1..4], b"PNG", "{}", kit.id);
        kits.shutdown().await;
        tested.push(kit.id);
    }
    eprintln!("tested: {tested:?}");
}

/// A PNG's width and height, from its header.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(png.get(1..4), Some(&b"PNG"[..]), "a PNG");
    let word = |at: usize| {
        let bytes: [u8; 4] = png.get(at..at + 4).and_then(|bytes| bytes.try_into().ok()).unwrap_or_default();
        u32::from_be_bytes(bytes)
    };
    (word(16), word(20))
}

/// The codes of a kit's check catalogue (`agent/checks.json`, KHP K17) in its package, when the
/// package is built (`scripts/build-kit-ui.sh <kit>`).
fn catalogue(kit: &str) -> Option<Vec<String>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public/kits").join(format!("{kit}-ui/agent/checks.json"));
    let entries: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    Some(entries.iter().filter_map(|entry| entry["code"].as_str().map(str::to_owned)).collect())
}

/// Design is Agent-ready (KHP A38, A39, A41) through the agent's tools on its headless executable:
/// the check answers codes of its catalogue, inspect previews a diagnostic's target and a page
/// with the kit's own `file.render`, and export writes PNG, JPEG, SVG, and PDF files as new files
/// without changing or saving the design, however the kit reports the commands' view revision.
/// Cases: kition.agent.kit-export/design-formats, kition.agent.kit-preview/design-target.
#[tokio::test]
async fn the_agent_checks_previews_and_exports_a_design() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/Screen.kdesign");
    let executable = match binary("kit.design", &fixture) {
        Executable::Found(executable) => executable,
        Executable::Missing | Executable::Stale(_) => {
            skip(format!("kit.design: build kition-design (cargo build -p kition-design in kition-design) or set {}", variable("kit.design")));
            return;
        }
    };
    let kit = definition(&executable, "kit.design");
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("work")).unwrap_or_else(|err| panic!("{err}"));
    let original = std::fs::read(&fixture).unwrap_or_else(|err| panic!("{err}"));
    let file = dir.path().join("work/Screen.kdesign");
    std::fs::write(&file, &original).unwrap_or_else(|err| panic!("{err}"));
    let kits = manager(dir.path(), kit, executable);
    let call = |name: &'static str, input: Value| {
        let kits = &kits;
        async move {
            kition_kits::tools::call(kits, name, &input)
                .await
                .unwrap_or_else(|| panic!("{name} is a kit tool"))
                .unwrap_or_else(|err| panic!("{name}: {}", err.message))
        }
    };
    let offered: Vec<String> = kition_kits::tools::installed(&kits).into_iter().map(|spec| spec.name).collect();
    assert!(offered.iter().any(|name| name == "design_export"), "{offered:?}");

    // A layer off whole pixels: the check reports it with the layer as its target.
    call(
        "design_run",
        json!({ "path": "work/Screen.kdesign", "steps": [{ "command": "node.add", "params": { "kind": "rectangle", "parent": "page:1", "frame": { "x": 10.5, "y": 10.5, "width": 40, "height": 40 } } }] }),
    )
    .await;
    let edited = std::fs::read(&file).unwrap_or_else(|err| panic!("{err}"));
    let checked = call("design_check", json!({ "path": "work/Screen.kdesign" })).await;
    let diagnostics = checked.output["diagnostics"].as_array().cloned().unwrap_or_default();
    let codes: Vec<&str> = diagnostics.iter().filter_map(|diagnostic| diagnostic["code"].as_str()).collect();
    assert!(codes.contains(&"design.off-pixel"), "{codes:?}");
    match catalogue("design") {
        Some(known) => assert!(codes.iter().all(|code| known.iter().any(|known| known == code)), "every code is in the catalogue: {codes:?}"),
        None => eprintln!("no design package: the catalogue codes were not compared"),
    }
    let target = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "design.off-pixel")
        .map(|diagnostic| diagnostic["target"].clone())
        .unwrap_or_default();
    assert!(target["objectId"].as_str().is_some_and(|id| id.starts_with("shape:")), "{target}");

    // The diagnostic's layer, drawn by the kit on whole pixels, then twice the size.
    let layer = call("design_inspect", json!({ "path": "work/Screen.kdesign", "target": target, "preview": true })).await;
    let [preview] = layer.previews.as_slice() else { panic!("one preview: {}", layer.previews.len()) };
    assert_eq!(png_size(&preview.png), (41, 41), "{}", preview.caption);
    assert!(preview.caption.contains("shape:"), "{}", preview.caption);
    let doubled = call("design_inspect", json!({ "path": "work/Screen.kdesign", "target": target, "scale": 2, "preview": true })).await;
    assert_eq!(png_size(&doubled.previews[0].png), (82, 82));
    let page = call("design_inspect", json!({ "path": "work/Screen.kdesign", "target": { "id": "page:1" }, "maxSize": 64, "preview": true })).await;
    let (width, height) = png_size(&page.previews[0].png);
    assert!(width.max(height) <= 64, "{width} x {height}");
    assert!(page.previews[0].caption.contains("page:1"), "{}", page.previews[0].caption);

    // Every format the kit exports, as a new file; the design is neither changed nor saved.
    let magic: [(&str, &[u8]); 4] = [("png", b"\x89PNG"), ("jpg", b"\xff\xd8\xff"), ("svg", b"<svg"), ("pdf", b"%PDF")];
    for (format, start) in magic {
        let to = format!("exports/Screen.{format}");
        let exported = call("design_export", json!({ "path": "work/Screen.kdesign", "to": to })).await;
        assert_eq!(exported.output["files"][0]["path"], to);
        assert_eq!(exported.output["files"][0]["created"], true);
        let bytes = std::fs::read(dir.path().join(&to)).unwrap_or_else(|err| panic!("{err}"));
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).into_owned();
        assert!(bytes.starts_with(start) || (format == "svg" && head.contains("<svg")), "{format}: {head:?}");
        assert_eq!(exported.output["bytes"], bytes.len());
    }
    let again = call("design_export", json!({ "path": "work/Screen.kdesign", "to": "exports/Screen.png", "options": { "scale": 2 } })).await;
    assert_eq!(again.output["files"][0]["path"], "exports/Screen 2.png", "an existing file is never replaced");
    let first = std::fs::read(dir.path().join("exports/Screen.png")).unwrap_or_default();
    let second = std::fs::read(dir.path().join("exports/Screen 2.png")).unwrap_or_default();
    assert_eq!(png_size(&second).0, png_size(&first).0 * 2, "options reach the kit");
    let refused = kition_kits::tools::call(&kits, "design_export", &json!({ "path": "work/Screen.kdesign", "to": "exports/Screen.gif" }))
        .await
        .and_then(Result::err)
        .map(|err| err.message)
        .unwrap_or_default();
    assert!(refused.contains("png, jpg, webp, svg, pdf, xml, fig, or mp4"), "{refused}");
    let after = call("design_inspect", json!({ "path": "work/Screen.kdesign", "preview": false })).await;
    assert_eq!(after.output["dirty"], false, "renders and exports are not edits");
    assert_eq!(std::fs::read(&file).unwrap_or_default(), edited, "and the design on disk is as it was saved");
    kits.shutdown().await;
}

/// The names of a design's layers, in tree order, as `design_query` reads them from the object
/// model, with their object ids.
async fn design_layers(kits: &KitManager, path: &str) -> Vec<(String, String)> {
    let read = kition_kits::tools::call(kits, "design_query", &json!({ "path": path, "follow": "nodes", "fields": ["name"] }))
        .await
        .unwrap_or_else(|| panic!("design_query is a kit tool"))
        .unwrap_or_else(|err| panic!("design_query: {}", err.message));
    read.output["objects"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|object| (object["id"].as_str().unwrap_or_default().to_owned(), object["fields"]["name"].as_str().unwrap_or_default().to_owned()))
        .collect()
}

/// Design on engine contract 2 serves its object model (schema `kit.design`, namespace `Design`) to the
/// agent through its headless executable: `design_query` describes the schema and reads the layer
/// tree, `design_run` renames a layer and draws another in one call and saves it (a failing step
/// keeps nothing of its run), the agent's undo and redo take the run's steps back and forward, and
/// the saved file carries its KDM state, so the layers keep their object ids when the design is
/// opened again. Design's edits are its commands: it offers no batch.
/// Cases: kition.agent.kit-object-model/design-headless.
#[tokio::test]
async fn the_agent_reads_and_edits_a_design_through_its_object_model() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/Screen.kdesign");
    let executable = match binary("kit.design", &fixture) {
        Executable::Found(executable) => executable,
        Executable::Missing | Executable::Stale(_) => {
            skip(format!("kit.design: build kition-design (cargo build -p kition-design in kition-design) or set {}", variable("kit.design")));
            return;
        }
    };
    let kit = definition(&executable, "kit.design");
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("work")).unwrap_or_else(|err| panic!("{err}"));
    let file = dir.path().join("work/Screen.kdesign");
    std::fs::copy(&fixture, &file).unwrap_or_else(|err| panic!("{err}"));
    let path = "work/Screen.kdesign";
    let kits = manager(dir.path(), kit, executable.clone());
    let call = |name: &'static str, input: Value| {
        let kits = &kits;
        async move { kition_kits::tools::call(kits, name, &input).await.unwrap_or_else(|| panic!("{name} is a kit tool")) }
    };

    // The schema: the root `Design`, its layer tree of `Node` objects (`describe: "types"`, with
    // the root read beside it).
    let described = call("design_query", json!({ "path": path, "describe": "types", "objects": ["root"] }))
        .await
        .unwrap_or_else(|err| panic!("design_query: {}", err.message));
    assert_eq!(described.output["objects"][0]["id"], "design");
    assert_eq!(described.output["objects"][0]["type"], "Design");
    let types = described.output["types"].as_str().unwrap_or_default();
    assert!(types.contains("Design (root)") && types.contains("nodes: tree of Node"), "{types}");
    assert_eq!(
        kits.described("kit.design").map(|schema| schema["kit"].clone()),
        Some(json!("kit.design")),
        "the kit's schema is kept for the tools' argument enums"
    );
    let before = design_layers(&kits, path).await;
    let names: Vec<&str> = before.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["Page 1", "Frame 1", "Rectangle"]);
    let rectangle = before[2].0.clone();

    // One run: rename the rectangle and draw another one; saved.
    call(
        "design_run",
        json!({ "path": path, "steps": [
            { "command": "node.set", "params": { "ids": [rectangle], "props": { "name": "Hero card" } } },
            { "command": "node.add", "params": { "kind": "rectangle", "parent": "page:1", "frame": { "x": 600, "y": 120, "width": 200, "height": 120 } } }
        ] }),
    )
    .await
    .unwrap_or_else(|err| panic!("design_run: {}", err.message));
    let edited = design_layers(&kits, path).await;
    assert_eq!(edited.len(), 4, "{edited:?}");
    assert!(edited.contains(&(rectangle.clone(), "Hero card".to_owned())));
    let saved = std::fs::read(&file).unwrap_or_else(|err| panic!("{err}"));
    // The file is the KDM state itself: its KDM metadata and content entries (meta.json, content.json).
    for entry in [&b"meta.json"[..], &b"content.json"[..]] {
        assert!(saved.windows(entry.len()).any(|window| window == entry), "the saved design carries its KDM state");
    }

    // The agent's undo takes the run's steps back one by one, the last first; its redo brings them
    // back.
    let history = |command: &'static str| {
        let call = &call;
        async move {
            call("design_run", json!({ "path": path, "steps": [{ "command": command }], "save": false }))
                .await
                .unwrap_or_else(|err| panic!("design_run {command}: {}", err.message));
        }
    };
    history("edit.undo").await;
    let undone = design_layers(&kits, path).await;
    let names: Vec<&str> = undone.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["Page 1", "Frame 1", "Hero card"], "undo takes the new rectangle back");
    assert_eq!(undone[2].0, rectangle);
    history("edit.undo").await;
    assert_eq!(design_layers(&kits, path).await, before, "a second undo takes the rename back");
    history("edit.redo").await;
    assert_eq!(design_layers(&kits, path).await, undone, "redo brings the rename back");
    history("edit.redo").await;
    assert_eq!(design_layers(&kits, path).await, edited, "a second redo brings the rectangle back");

    // A failing step changes nothing, in the open design and in its file, and names itself.
    let refused = call(
        "design_run",
        json!({ "path": path, "steps": [
            { "command": "node.set", "params": { "ids": [rectangle], "props": { "name": "Never" } } },
            { "command": "node.set", "params": { "ids": ["shape:999999"], "props": { "name": "x" } } }
        ] }),
    )
    .await
    .err()
    .unwrap_or_else(|| panic!("a run with a missing target fails"));
    assert_eq!(refused.code.as_str(), "command-failed", "{}", refused.message);
    assert!(refused.message.contains("not-found: `ids[0]` is \"shape:999999\""), "the error tells which id is missing: {}", refused.message);
    assert_eq!(refused.index, Some(1), "the failing step is named");
    assert_eq!(design_layers(&kits, path).await, edited, "nothing of the run was kept");
    assert_eq!(std::fs::read(&file).ok(), Some(saved), "the file is as the first run saved it");

    // The same over an unsaved edit: the edit stays, and is still the agent's to undo.
    let rename = |name: &str| json!({ "command": "node.set", "params": { "ids": [rectangle], "props": { "name": name } } });
    call("design_run", json!({ "path": path, "steps": [rename("Unsaved card")], "save": false }))
        .await
        .unwrap_or_else(|err| panic!("design_run: {}", err.message));
    let unsaved = design_layers(&kits, path).await;
    assert_eq!(unsaved[2].1, "Unsaved card");
    let missing = json!({ "command": "node.set", "params": { "ids": ["shape:999999"], "props": { "name": "x" } } });
    call("design_run", json!({ "path": path, "steps": [rename("Never"), missing] }))
        .await
        .err()
        .unwrap_or_else(|| panic!("a run with a missing target fails"));
    assert_eq!(design_layers(&kits, path).await, unsaved, "the unsaved edit stays");
    history("edit.undo").await;
    assert_eq!(design_layers(&kits, path).await, edited, "and the agent's undo takes it back");
    kits.shutdown().await;

    // Opened again, the design is its saved KDM state: the same objects, the rename kept.
    let again = manager(dir.path(), kit, executable);
    assert_eq!(design_layers(&again, path).await, edited);
    again.shutdown().await;
}

/// Design schema `kit.design` v2 keeps the libraries a design uses as `Library` objects in
/// `Design.libraries` (kition-design `docs/kdm.md`, V9). Through the headless executable the agent reads
/// them with `design_query`, each with the library file's path as the design names it, and the
/// engine reads the linked file beside the design through its host's lent files (`library.list`),
/// never a copy. The fixtures were made with the Design package's engine: `Design System.kdesign` is a
/// design published as a library (one component, "Button/Primary"), and `App.kdesign` links it
/// (`library.add` with `Design System.kdesign`) and holds one instance of the button.
/// Cases: kition.kit-links.pick-link/design-library-headless.
#[tokio::test]
async fn the_agent_reads_the_libraries_a_design_links() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let executable = match binary("kit.design", &fixtures.join("App.kdesign")) {
        Executable::Found(executable) => executable,
        Executable::Missing | Executable::Stale(_) => {
            skip(format!("kit.design: build kition-design (cargo build -p kition-design in kition-design) or set {}", variable("kit.design")));
            return;
        }
    };
    let kit = definition(&executable, "kit.design");
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("work")).unwrap_or_else(|err| panic!("{err}"));
    for name in ["App.kdesign", "Design System.kdesign"] {
        std::fs::copy(fixtures.join(name), dir.path().join("work").join(name)).unwrap_or_else(|err| panic!("{err}"));
    }
    let path = "work/App.kdesign";
    let kits = manager(dir.path(), kit, executable);
    let call = |name: &'static str, input: Value| {
        let kits = &kits;
        async move { kition_kits::tools::call(kits, name, &input).await.unwrap_or_else(|| panic!("{name} is a kit tool")) }
    };

    let described =
        call("design_query", json!({ "path": path, "describe": "types" })).await.unwrap_or_else(|err| panic!("design_query: {}", err.message));
    let types = described.output["types"].as_str().unwrap_or_default();
    assert!(types.contains("libraries: list of Library"), "schema v2 lists the design's libraries: {types}");
    let read = call("design_query", json!({ "path": path, "follow": "libraries", "fields": ["name", "path", "version"] }))
        .await
        .unwrap_or_else(|err| panic!("design_query: {}", err.message));
    let libraries = read.output["objects"].as_array().cloned().unwrap_or_default();
    assert_eq!(libraries.len(), 1, "{}", read.output);
    assert_eq!(libraries[0]["type"], "Library", "{}", read.output);
    assert_eq!(libraries[0]["fields"]["name"], "Design System");
    assert_eq!(libraries[0]["fields"]["path"], "Design System.kdesign");

    // library.list is the editor's command (the kit's `agent.editorOnly`): the person runs it.
    let opened = kits.open(Caller::User, path).await.unwrap_or_else(|err| panic!("open: {err}"));
    let listed = kits
        .execute(Caller::User, "kit.design", &opened.document_id, "library.list", Map::new())
        .await
        .unwrap_or_else(|err| panic!("library.list: {err}"))
        .result
        .unwrap_or_default();
    let listed = &listed["libraries"][0];
    assert_eq!(listed["path"], "Design System.kdesign", "{listed}");
    assert_eq!(listed["version"], 1, "{listed}");
    assert!(listed.get("error").is_none(), "the linked file is read: {listed}");
    kits.shutdown().await;
    let library = std::fs::read(dir.path().join("work/Design System.kdesign")).unwrap_or_else(|err| panic!("{err}"));
    let fixture = std::fs::read(fixtures.join("Design System.kdesign")).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(library, fixture, "the library file is read, never written");

    // Without the file, the engine says it cannot read the library: it read the linked file.
    std::fs::remove_file(dir.path().join("work/Design System.kdesign")).unwrap_or_else(|err| panic!("{err}"));
    let Some(executable) = (match binary("kit.design", &fixtures.join("App.kdesign")) {
        Executable::Found(executable) => Some(executable),
        Executable::Missing | Executable::Stale(_) => None,
    }) else {
        panic!("the executable is still there")
    };
    let again = manager(dir.path(), kit, executable);
    let opened = again.open(Caller::User, path).await.unwrap_or_else(|err| panic!("open: {err}"));
    let missing = again
        .execute(Caller::User, "kit.design", &opened.document_id, "library.list", Map::new())
        .await
        .unwrap_or_else(|err| panic!("library.list: {err}"))
        .result
        .unwrap_or_default();
    let missing = &missing["libraries"][0];
    assert!(missing["error"].as_str().is_some_and(|error| error.starts_with("Design System.kdesign")), "{missing}");
    again.shutdown().await;
}

/// The kit of each kind of file among the documents Kition ships.
const EXAMPLE_KITS: &[(&str, &str)] = &[
    ("dxf", "kit.cad"),
    ("docx", "kit.doc"),
    ("html", "kit.html"),
    ("kboard", "kit.board"),
    ("kdesign", "kit.design"),
    ("kfilm", "kit.film"),
    ("klayout", "kit.layout"),
    ("kmotion", "kit.motion"),
    ("kscene", "kit.scene"),
    ("ktable", "kit.table"),
    ("kvector", "kit.vector"),
    ("md", "kit.note"),
    ("pdf", "kit.pdf"),
    ("pptx", "kit.slide"),
    ("psd", "kit.photo"),
    ("xlsx", "kit.sheet"),
];

/// The documents under `folder`, at any depth: the files of a kind [`EXAMPLE_KITS`] names.
fn documents(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap_or_else(|err| panic!("{}: {err}", folder.display())) {
        let path = entry.unwrap_or_else(|err| panic!("{}: {err}", folder.display())).path();
        if path.is_dir() {
            found.extend(documents(&path));
        } else if path.extension().is_some_and(|extension| EXAMPLE_KITS.iter().any(|(known, _)| extension == *known)) {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// Every document Kition ships for a new workspace (`public/onboarding`: the first-run examples,
/// the table templates and the guides) opens in the kit this Kition pins, which finds no value its
/// schema does not allow: a kit that renames a stored member leaves the documents of an earlier
/// build unreadable, or readable without it. Case: regressions/issue-first-run-examples-refused.
#[tokio::test]
async fn every_first_run_example_opens_in_its_pinned_kit() {
    let shipped = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public/onboarding");
    let files = documents(&shipped);
    for (extension, id) in EXAMPLE_KITS {
        let examples = shipped.join("project");
        let shown = files.iter().any(|file| file.starts_with(&examples) && file.extension().is_some_and(|known| known == *extension));
        assert!(shown, "no first-run example shows {id} (.{extension})");
    }
    let mut refused = Vec::new();
    for file in &files {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let extension = file.extension().unwrap_or_default().to_string_lossy().into_owned();
        let Some((_, id)) = EXAMPLE_KITS.iter().find(|(known, _)| *known == extension) else { panic!("{name}: no kit is named for .{extension}") };
        let executable = match binary(id, file) {
            Executable::Found(executable) => executable,
            Executable::Missing | Executable::Stale(_) => {
                skip(format!("{name}: build {id}'s executable or set {}", variable(id)));
                continue;
            }
        };
        let kit = definition(&executable, id);
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::fs::copy(file, dir.path().join(&name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        let kits = manager(dir.path(), kit, executable);
        let tool = format!("{}_check", id.trim_start_matches("kit."));
        match kition_kits::tools::call(&kits, &tool, &json!({ "path": name })).await {
            None => refused.push(format!("{name}: {tool} is no tool of {id}")),
            Some(Err(error)) => refused.push(format!("{name}: {}", error.message)),
            Some(Ok(checked)) => {
                let diagnostics = checked.output["diagnostics"].as_array().cloned().unwrap_or_default();
                refused.extend(
                    diagnostics
                        .iter()
                        .filter(|diagnostic| diagnostic["code"].as_str().is_some_and(|code| code.ends_with(".invalid-value")))
                        .map(|diagnostic| format!("{name}: {}", diagnostic["message"])),
                );
            }
        }
        kits.shutdown().await;
    }
    assert!(
        refused.is_empty(),
        "these need the form the pinned kits read (the examples: scripts/build-starter-project.mjs):\n{}",
        refused.join("\n")
    );
}
