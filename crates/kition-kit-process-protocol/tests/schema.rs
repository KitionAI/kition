// Copied from kition-sdk crates/kition-kit-process-protocol/tests/schema.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Every type serializes to JSON that the contract schemas accept, and the
//! schemas' own example shapes deserialize back into the types.

use kition_kit_process_protocol::error::{ErrorData, ErrorReason};
use kition_kit_process_protocol::launch::Surface;
use kition_kit_process_protocol::template::*;
use kition_kit_process_protocol::types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

const PROTOCOL: &str = include_str!("../../../contracts/kit/kit-process-protocol.schema.json");

fn parse(schema: &str) -> Value {
    serde_json::from_str(schema).unwrap_or_else(|err| panic!("{err}"))
}

fn check(schema: &Value, instance: &Value) {
    let validator = jsonschema::validator_for(schema).unwrap_or_else(|err| panic!("{err}"));
    let errors: Vec<String> = validator.iter_errors(instance).map(|error| format!("{} at {}", error, error.instance_path())).collect();
    assert!(errors.is_empty(), "{instance}\n{}", errors.join("\n"));
}

/// Validates against one `$defs` entry of the protocol schema by pointing
/// the root at it.
fn check_def(def: &str, instance: &Value) {
    let mut schema = parse(PROTOCOL);
    assert!(schema["$defs"].get(def).is_some(), "no $defs/{def}");
    schema["$ref"] = Value::from(format!("#/$defs/{def}"));
    check(&schema, instance);
}

/// Serializes, validates, and checks that deserializing gives the value back.
fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(def: &str, value: &T) {
    let json = serde_json::to_value(value).unwrap_or_else(|err| panic!("{err}"));
    check_def(def, &json);
    let back: T = serde_json::from_value(json).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(&back, value);
}

const HANDLE: &str = "fh_9c1d0123456789abcdef0123456789ab";

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn state() -> DocumentState {
    DocumentState {
        document_id: "d1".into(),
        name: "a.psd".into(),
        title: "a.psd".into(),
        format: "psd".into(),
        read_only: false,
        dirty: true,
        can_undo: true,
        can_redo: false,
        conflict: false,
        encrypted: false,
    }
}

#[test]
fn lifecycle_shapes_match_the_schema() {
    round_trip(
        "initializeParams",
        &InitializeParams {
            protocol_version: 1,
            token: TOKEN.into(),
            role: Role::Host,
            client: ClientInfo { name: "Kition".into(), version: "0.1.0".into() },
            locale: Some("zh-CN".into()),
            appearance: Some(Appearance::Light),
            host_services: vec![HOST_SERVICE_FILES.into(), HOST_SERVICE_FILES_PRINT.into()],
            features: Vec::new(),
        },
    );
    round_trip(
        "initializeParams",
        &InitializeParams {
            protocol_version: 1,
            token: TOKEN.into(),
            role: Role::Agent,
            client: ClientInfo { name: "Kition agent".into(), version: "0.1.0".into() },
            locale: None,
            appearance: None,
            host_services: Vec::new(),
            features: Vec::new(),
        },
    );
    // An agent that connects on its own and asks for times in seconds.
    round_trip(
        "initializeParams",
        &InitializeParams {
            protocol_version: 1,
            token: TOKEN.into(),
            role: Role::Agent,
            client: ClientInfo { name: "my-agent".into(), version: "1.0.0".into() },
            locale: None,
            appearance: None,
            host_services: Vec::new(),
            features: vec![TIME_SECONDS_FEATURE.into()],
        },
    );
    round_trip(
        "initializeResult",
        &InitializeResult {
            protocol_version: 1,
            kit: KitInfo { id: "kit.photo".into(), version: "0.1.0".into() },
            capabilities: Capabilities {
                surfaces: vec![Surface::Headless],
                formats: Formats { open: vec!["psd".into()], save: vec!["psd".into()], export: vec!["png".into()] },
                features: vec!["view.describe".into()],
                capabilities: vec![DOCUMENT_TEXT_CAPABILITY.into()],
            },
        },
    );
    round_trip("setPreferencesParams", &SetPreferencesParams { locale: Some("en-US".into()), appearance: Some(Appearance::Dark) });
    round_trip("cancelRequestParams", &CancelRequestParams { id: 4.into() });
    round_trip("emptyResult", &Empty {});
}

#[test]
fn document_shapes_match_the_schema() {
    round_trip("documentState", &state());
    round_trip("documentState", &DocumentState { read_only: true, dirty: false, ..state() });
    round_trip("documentState", &DocumentState { conflict: true, ..state() });
    round_trip("documentState", &DocumentState { encrypted: true, ..state() });
    round_trip(
        "documentOpenParams",
        &DocumentOpenParams {
            file: HANDLE.into(),
            read_only: Some(false),
            create: Some(CreateDocument { format: "psd".into(), options: Some(Map::from_iter([("width".into(), json!(1920))])) }),
            password: None,
        },
    );
    let with_password = DocumentOpenParams { file: HANDLE.into(), read_only: None, create: None, password: Some(Password::new("tiger")) };
    round_trip("documentOpenParams", &with_password);
    assert_eq!(serde_json::to_value(&with_password).unwrap(), json!({ "file": HANDLE, "password": "tiger" }));
    assert!(!format!("{with_password:?}").contains("tiger"), "a password is never printed");
    let wrong = serde_json::from_value::<DocumentOpenParams>(json!({ "file": HANDLE, "password": 1234 })).unwrap_err();
    assert!(!wrong.to_string().contains("1234"), "{wrong}");
    round_trip("documentListResult", &DocumentListResult { documents: vec![state()] });
    round_trip("documentRefParams", &DocumentRef { document_id: "d1".into() });
    round_trip("documentSaveAsParams", &DocumentSaveAsParams { document_id: "d1".into(), file: HANDLE.into(), format: Some("psd".into()) });
    round_trip("documentExportParams", &DocumentExportParams { document_id: "d1".into(), file: HANDLE.into(), format: "png".into(), options: None });
    round_trip("documentWritten", &DocumentWritten { name: "b.png".into(), version: "\"1791704599-22779\"".into() });
    let doc_id = "0193f2a4-7c1e-7d3a-9b2c-4f5e6a7b8c9d";
    round_trip("documentIdentityParams", &DocumentIdentityParams { file: HANDLE.into() });
    round_trip("documentIdentityResult", &DocumentIdentityResult { doc_id: Some(doc_id.into()) });
    round_trip("documentIdentityResult", &DocumentIdentityResult { doc_id: None });
    assert_eq!(serde_json::to_value(DocumentIdentityResult { doc_id: None }).unwrap(), json!({ "docId": null }), "no identity is an explicit null");
    round_trip("documentForkParams", &DocumentForkParams { file: HANDLE.into(), target: HANDLE.into() });
    round_trip("documentForkResult", &DocumentForkResult { doc_id: Some(doc_id.into()), name: "b.kboard".into(), version: "v1".into() });
    round_trip("documentForkResult", &DocumentForkResult { doc_id: None, name: "b.kboard".into(), version: "v1".into() });
    round_trip(
        "templateInstantiateParams",
        &TemplateInstantiateParams { file: HANDLE.into(), target: HANDLE.into(), properties: None, comments: None, assets: None },
    );
    round_trip(
        "templateInstantiateParams",
        &TemplateInstantiateParams {
            file: HANDLE.into(),
            target: HANDLE.into(),
            properties: Some(TemplateProperties { author: Some("Ada".into()), title: None }),
            comments: Some(TemplateComments::Keep),
            assets: Some(HANDLE.into()),
        },
    );
    let picture =
        kition_kdm::asset::AssetRef { asset: format!("kition-asset:{}", "a".repeat(64)), mime: "image/png".into(), name: None, size: Some(3) };
    let instance = TemplateInstantiateResult {
        name: "contract.docx".into(),
        version: "v1".into(),
        format: "docx".into(),
        lossy: vec![Lossy { code: "macros_dropped".into(), detail: "The macros were left out.".into() }],
        assets: TemplateAssets { copied: vec![picture.clone()], missing: vec![picture] },
        properties: Some(TemplateProperties { author: None, title: Some("Lease".into()) }),
    };
    round_trip("templateInstantiateResult", &instance);
    let bare = TemplateInstantiateResult { lossy: Vec::new(), assets: TemplateAssets::default(), properties: None, ..instance };
    round_trip("templateInstantiateResult", &bare);
    let answered = serde_json::to_value(&bare).unwrap();
    assert_eq!(
        answered,
        json!({ "name": "contract.docx", "version": "v1", "format": "docx", "lossy": [], "assets": { "copied": [], "missing": [] } })
    );
    assert!(answered.get("docId").is_none(), "an instance reports no id (TP3)");
    round_trip("documentCloseParams", &DocumentCloseParams { document_id: "d1".into(), discard_changes: Some(true) });
    round_trip("documentTextParams", &DocumentTextParams { document_id: "d1".into(), limit: Some(DOCUMENT_TEXT_LIMIT) });
    round_trip("documentTextParams", &DocumentTextParams { document_id: "d1".into(), limit: None });
    round_trip(
        "documentTextResult",
        &DocumentTextResult {
            text: "Hello\nworld".into(),
            truncated: false,
            parts: vec![TextPart { label: "Page 1".into(), start: 0, end: 5 }, TextPart { label: "Page 2".into(), start: 6, end: 11 }],
        },
    );
    round_trip("documentTextResult", &DocumentTextResult::default());
    round_trip("documentDidSaveParams", &DocumentDidSaveParams { document_id: "d1".into(), name: "a.psd".into(), version: "v2".into() });
}

/// cases/regressions/issue-command-output: a command may say what it answers (`output`, the
/// engine's `outputSchema` as JSON Schema, KHP A1), as kition-base's kit server lists it in
/// `command.list`; the host keeps it.
#[test]
fn a_command_may_say_what_it_answers() {
    let listed = json!({
        "id": "file.render",
        "title": "Render preview",
        "group": "file",
        "params": { "type": "object" },
        "output": {
            "type": "object",
            "properties": { "png": { "type": "string" } },
            "required": ["png"]
        },
        "mutates": false,
        "enabled": true
    });
    check_def("commandInfo", &listed);
    let command: CommandInfo = serde_json::from_value(listed.clone()).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(command.output.as_ref(), Some(&listed["output"]));
    round_trip("commandInfo", &command);
}

#[test]
fn command_and_view_shapes_match_the_schema() {
    let command = CommandInfo {
        keywords: Vec::new(),
        id: "layer.newAdjustmentLayer.curves".into(),
        title: "Curves".into(),
        description: Some("Adds a curves adjustment layer.".into()),
        group: "adjust".into(),
        params: json!({"type": "object"}),
        output: None,
        mutates: true,
        enabled: true,
        menu: vec!["Image".into(), "Adjustments".into()],
        shortcut: Some("Cmd+M".into()),
    };
    round_trip("commandsListParams", &CommandsListParams { document_id: Some("d1".into()), groups: Some(vec!["adjust".into()]) });
    round_trip("commandsListResult", &CommandsListResult { commands: vec![command] });
    round_trip(
        "commandsExecuteParams",
        &CommandsExecuteParams {
            document_id: "d1".into(),
            command: "layer.new.layer".into(),
            params: Map::from_iter([("name".into(), json!("Ink"))]),
            origin: Origin::Agent,
            origin_label: None,
        },
    );
    round_trip(
        "commandsExecuteParams",
        &CommandsExecuteParams {
            document_id: "d1".into(),
            command: "link.retarget".into(),
            params: Map::new(),
            origin: Origin::System,
            origin_label: Some("emailsync".into()),
        },
    );
    round_trip("commandsExecuteResult", &CommandsExecuteResult { changed: true, result: Some(json!({"layer": 3})) });
    round_trip(
        "commandsDidChangeEnabledParams",
        &CommandsDidChangeEnabledParams { document_id: "d1".into(), enabled: vec!["edit.undo".into()], disabled: Vec::new() },
    );
    round_trip(
        "viewScreenshotParams",
        &ViewScreenshotParams { document_id: "d1".into(), scope: ScreenshotScope::Canvas, max_size: Some(1024), scale: None, target: None },
    );
    round_trip(
        "viewScreenshotParams",
        &ViewScreenshotParams {
            document_id: "d1".into(),
            scope: ScreenshotScope::Canvas,
            max_size: None,
            scale: Some(2.0),
            target: Some(Map::from_iter([("path".to_owned(), json!("layer:12"))])),
        },
    );
    round_trip("image", &Image::png(1, 1, "iVBORw0KGgo=".into()));
    round_trip("viewDescribeResult", &ViewDescribeResult { summary: "2 layers".into(), state: Map::from_iter([("layers".into(), json!([]))]) });
}

/// Section 5.1: what a kit asks its host for, and what the host answers.
#[test]
fn host_service_shapes_match_the_schema() {
    let stat = FileStat {
        handle: HANDLE.into(),
        name: "Q3 report.pdf".into(),
        kind: FileKind::File,
        size: Some(482_113),
        mime: Some("application/pdf".into()),
        version: Some("\"1791704599-22779\"".into()),
        rights: vec![FileRight::Read, FileRight::Write],
    };
    round_trip("fileStat", &stat);
    round_trip("fileStat", &FileStat { version: None, size: None, mime: None, rights: vec![FileRight::Create], ..stat.clone() });
    round_trip("fileRefParams", &FileRef { handle: HANDLE.into() });
    round_trip("filesReadParams", &FilesReadParams { handle: HANDLE.into(), offset: Some(0), length: Some(FILE_CHUNK as u64) });
    round_trip("filesReadResult", &FilesReadResult { data: "R1JJRA==".into(), version: "v1".into(), size: 4 });
    round_trip("filesListResult", &FilesListResult { files: vec![stat] });
    round_trip(
        "filesWriteParams",
        &FilesWriteParams {
            handle: HANDLE.into(),
            data: "R1JJRA==".into(),
            offset: 0,
            last: Some(true),
            expected: Some("v1".into()),
            protects: Some(true),
        },
    );
    let chunk = FilesWriteParams { handle: HANDLE.into(), data: String::new(), offset: 0, last: Some(true), expected: None, protects: None };
    let chunk = serde_json::to_value(chunk).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(chunk["final"], true, "the wire name is `final`");
    round_trip("filesWriteResult", &FilesWriteResult { version: Some("v2".into()) });
    round_trip("filesWriteResult", &FilesWriteResult::default());
    round_trip(
        "filesCreateParams",
        &FilesCreateParams { suggested_name: "Out.png".into(), mime: Some("image/png".into()), folder: None, document_id: Some("d1".into()) },
    );
    round_trip("filesResolveParams", &FilesResolveParams { document_id: Some("d1".into()), file: None, link: "../media/a.png".into() });
    round_trip("filesResolveParams", &FilesResolveParams { document_id: None, file: Some(HANDLE.into()), link: "media/a.png".into() });
    round_trip("filesReleaseParams", &FilesReleaseParams { handles: vec![HANDLE.into()] });
}

/// Section 5.1a: the fonts a host lends.
#[test]
fn font_service_shapes_match_the_schema() {
    round_trip(
        "fontsMatchParams",
        &FontsMatchParams {
            font_families: vec![
                FontUse { font_family: "SimSun".into(), weight: None, italic: None },
                FontUse { font_family: "Calibri".into(), weight: Some(700), italic: Some(true) },
            ],
        },
    );
    round_trip(
        "fontsMatchResult",
        &FontsMatchResult {
            faces: vec![LentFace {
                font: "font1".into(),
                font_family: "SimSun".into(),
                weight: 400,
                italic: false,
                index: 0,
                byte_length: 18_000_000,
            }],
        },
    );
    round_trip("fontsMatchResult", &FontsMatchResult::default());
    round_trip("fontsReadParams", &FontsReadParams { font: "font1".into(), offset: 0, length: FILE_CHUNK as u64 });
    round_trip("fontsReadResult", &FontsReadResult { data: "R1JJRA==".into() });
    round_trip(
        "fontsListResult",
        &FontsListResult {
            font_families: vec![
                FontFamilyEntry { font_family: "SimSun".into(), local_names: vec!["宋体".into()] },
                FontFamilyEntry { font_family: "Inter".into(), local_names: Vec::new() },
            ],
        },
    );
}

/// Section 5.1b: the files of a kit's lock that a host gets.
#[test]
fn resource_service_shapes_match_the_schema() {
    let path = "fonts/droid-sans-fallback/DroidSansFallbackFull.ttf";
    round_trip("resourcesFetchParams", &ResourcesFetchParams { paths: vec![path.into()] });
    let file = |status, detail: Option<&str>| ResourceFile { path: path.into(), status, detail: detail.map(str::to_owned) };
    let files = vec![
        file(ResourceStatus::Here, None),
        file(ResourceStatus::Coming, None),
        file(ResourceStatus::Unavailable, Some("no registry answered")),
        file(ResourceStatus::Unlisted, None),
    ];
    round_trip("resourcesFetchResult", &ResourcesFetchResult { files });
}

#[test]
fn notification_shapes_match_the_schema() {
    round_trip("answerPartParams", &AnswerPartParams { id: 7.into(), text: "{\"jsonrpc\":".into(), done: false });
    round_trip(
        "progressParams",
        &ProgressParams {
            token: kition_kit_process_protocol::RequestId::String("job-1".into()),
            title: "Rendering".into(),
            fraction: Some(0.5),
            done: false,
        },
    );
    round_trip("logParams", &LogParams { level: LogLevel::Warn, message: "slow GPU".into() });
}

#[test]
fn error_data_matches_the_schema() {
    for reason in ErrorReason::ALL {
        round_trip("errorData", &ErrorData { reason, detail: Some("detail".into()), errors: None, step: None });
    }
    round_trip("errorData", &ErrorData { reason: ErrorReason::InvalidParams, detail: Some("detail".into()), errors: None, step: Some(2) });
}

#[test]
fn schema_rejects_what_the_types_must_not_produce() {
    // A guard that check_def is not vacuous.
    let validator = |def: &str| {
        let mut schema = parse(PROTOCOL);
        schema["$ref"] = json!(format!("#/$defs/{def}"));
        jsonschema::validator_for(&schema).unwrap_or_else(|err| panic!("{err}"))
    };
    let mut bad = serde_json::to_value(state()).unwrap_or_else(|err| panic!("{err}"));
    bad["name"] = json!("/Users/someone/a.psd");
    assert!(!validator("documentState").is_valid(&bad), "a name is a last segment, never a path");
    // No URI where a handle goes, no workspace roots.
    assert!(!validator("documentOpenParams").is_valid(&json!({ "uri": "file:///tmp/a.psd" })));
    assert!(!validator("documentOpenParams").is_valid(&json!({ "file": "/tmp/a.psd" })));
    let mut init = json!({ "protocolVersion": 1, "token": TOKEN, "role": "host", "client": { "name": "h", "version": "1" } });
    assert!(validator("initializeParams").is_valid(&init));
    init["workspaceRoots"] = json!(["file:///tmp"]);
    assert!(!validator("initializeParams").is_valid(&init));
}

#[test]
fn taking_an_output_matches_the_schema() {
    for max in [None, Some(FILE_CHUNK as u64)] {
        round_trip("documentTakeOutputParams", &DocumentTakeOutputParams { document_id: "d1".into(), output: "out-1".into(), max });
    }
    round_trip("documentTakeOutputResult", &DocumentTakeOutputResult { data: "UklGRg==".into() });
}
