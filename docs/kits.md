# Kits: Editing Kit Files Inside Kition

Status: in use for all sixteen kits. Every kit draws its own editor, and every
new kit follows this guide.

This guide is how Kition implements the **Kit Harness Protocol (KHP)** and
the Kition kit platform, which are normative. KHP (how an AI agent uses a
kit) is [`spec/`](https://github.com/kitharness/kitharness/tree/main/spec)
in the `kitharness/kitharness` repository (aligned with DeepSeek
Harness contracts); the platform (engines, the Kit Data Model, the Kit UI
protocol, embedding) is `docs/platform/` in the
`KitionPkg/kition-base` repository (Apache-2.0), Kition Base: the crates, the npm package
`@kition/base` and the tools every kit is built on, which implement both. `KitionAI/kition-sdk` is
the SDK for applications that use kits; it carries Kition Base as its submodule `base/`, and no kit
depends on it.
Where this guide and KHP or the
platform disagree, they win and this guide is fixed. Every kit ships a
`kit.json` manifest checked by kition-base's `tools/check-manifest.mjs`. Its
`khp` field is the KHP version the kit conforms to (`"khp": "1.0"`, no alias
for the old `standard` field), and `level` the KHP tier it claims (`basic`,
`agent-ready`, `agent-ready-complete`), with `agent.drafts`,
`agent.objectModel`, and `agent.layout` saying which tools it offers. The
platform rules and levels key off the platform fields (`engine.contract`,
`model`, `ui`), never off `khp`.

## 1. The Decision

A kit's editor runs **inside the Kition tab**. The kit's engine is compiled to
WebAssembly (its *SDK*) and runs in a Web Worker. The kit's own editor (React,
on `@kition/base/editor`, in the kit repository's `web/`) draws the
menus, panels, and canvas around it, and Kition shows that editor in an
iframe over the Kit UI protocol (section 4). The kit's engine and editor form
one **kit package**, which needs nothing from Kition, so other applications
can embed the same package (section 4b). Kition ships every kit's
package inside the app: a person opens and edits every kit's files with nothing to install.

The kit's native executable still exists, but only `headless`: the runtime
starts it for the agent and for conversions. It never shows a window. For a
kit on the SDK the executable is the same `KitDocument` the page runs, served
over the Kit Protocol by kition-base's `kition-headless`, so it is a few lines
(`bindings/headless` in most kit repositories; section 2). The agent's tools for every kit are
`<prefix>_inspect`, `<prefix>_commands`, and `<prefix>_run`, generated from
the kit's definition (`photo_*`, `film_*`, `design_*`, `motion_*`,
`music_*`, `cad_*`, `slide_*`, `doc_*`, `sheet_*`, `pdf_*`).

When the file is open in a kit editor, those tools act on the editor itself
through the **Kit AI bridge** (standard A7 to A10), not on a headless copy:
the person sees the edit at once, it joins the editor's undo history, and the
header says "Edited by the agent" until the person edits again. The renderer
holds one event stream per window (`GET /v1/kits/bridge`, one JSON-RPC
message per event: `kit/documents`, `kit/call`, `kit/preview`) and answers
with `POST /v1/kits/bridge?session=` (and sends `kit.changed`). `KitFrame`
forwards it to the kit's editor as `ai/*` (`kition/kitBridge.ts`; runtime
side `crates/kition-kits/src/bridge.rs`). `kit/documents` names each open editor
with the capabilities its kit lists, and the runtime goes by them: with `context`
a step may say what it works on (`on`, `at`), with `changes` an answer says what
the call changed. A capability that is not passed on is refused as if the kit did
not have it. With no window open on the file, the agent uses the headless kit as before. Kition
Desktop ships every kit's editor and no headless executable, so its runtime says
it shows kits in editors (`KitManager::with_editors`, `crates/kition-api/src/app.rs`):
a kit without its executable offers the tools its open editor runs (all but
`<prefix>_create` and Motion's media tool), and the agent's prompt names only the
kit tools the turn offers. A call on a file no editor has open has a window open it
in an editor the person does not see (`KitManager::with_unseen_opener`; no tab, no
change of selection or recents), and the window closes it once the agent no longer
uses it (`useAgentUnseenFiles`). When no window does, the call answers `not-open`.

A person who uses other AI apps or scripts on files that are not open gets a kit's executable in
Settings › Kits (`src/features/settings/sections/kits/`), where it is called the kit's background
program. The page lists every kit of the build with its program (download, update, remove, how far a
download is, why it failed), its formats and the commands an agent is offered, the room all of it
takes, and the fonts and other files the kits share, with those no kit uses any more to remove. The
runtime answers it (`crates/kition-api/src/kit_programs.rs`: `/v1/kits/programs` and
`/v1/kits/shared-files`, for Kition's own window alone) with the store of the `kition` command line,
`~/.kition` (`KITION_HOME`; `kition_cli::shelf`, copied from kition-sdk), so `kition mcp` runs what was
downloaded there, and what `kition kit install` got is on the page.

- A program is the package `kits/kits.lock.json` pins with the kit's editor, checked by its integrity
  and size: the same version, so a file comes out the same whether its editor is open or not. After an
  update of Kition the older programs are shown as outdated until the person updates them. One the
  person pinned (`kition kit install <kit>@<version>`), or a newer one, stays.
- The commands come from the kit's engine in the app (`kition/kitCommands.ts`), without those its
  `agent.editorOnly` keeps from agents, so they are there before anything is downloaded.
- Kition's own agent does not run these programs: it works on open files, as above.

The same kit tools serve other harnesses as an MCP server: kition-base `crates/kition-kits`
(`tools.rs`, `mcp.rs`, copied here by `scripts/sync-kit-host.mjs`) with `POST /v1/mcp/kits` on
the running runtime (`crates/kition-kits-http`; Streamable HTTP, loopback, with the live bridge)
and the stdio `kition mcp --workspace <folder>` (`@kition/cli`) without Kition (headless kits;
`--list-kits` lists what it found, `--unified` serves one `kit_<action>` tool set). A kit is found
from its KHP manifest, never from a table: the kit packages' `kit.json` the desktop shell hands
the runtime (`public/kits/<kit>-ui/` in development), a `--kits-dir`, or the `kit.json` a headless
executable was built from (`--kit <path>`, and `KITION_KIT_<KIT>_BINARY` for development builds).
The tools' wording comes from the manifest's `agent.describe`, `agent.render`, and
`agent.export` (Kition platform K21).
DeepSeek Harness mounts them through kition-sdk's DeepSeek Harness plugin
(`plugins/deepseek-harness/kition-kits`, standard D1); its `test/e2e.sh` proves it with a real
DeepSeek Harness runtime.

Claude Code gets them as a plugin, kition-sdk `plugins/claude-code/kition-kits` (install with
`claude plugin marketplace add <kition-sdk>/plugins/claude-code`, then
`claude plugin install kition-kits@kition`): the MCP server on the project folder (`kition mcp`
from `@kition/cli`; `--unified`: one `kit_<action>` tool set routed to the
kit by the file's extension), one `<kit>-editing` skill per kit generated from the kit's
`agent/guide.md` (`node tools/agent-plugin-skills.mjs`, `--check` for drift), and the person's
draft review (`/kition-kits:drafts-list`, `-compare`, `-merge`, `-discard`; merge and discard only
the person starts). Its README covers the options, including serving kits from their repositories'
debug builds.

Every kit also gets two object-model tools (architecture section 13, `tools/model.rs`):
`<prefix>_query` reads objects by id (`root` for the document) or by following fields from the
root (`follow: "slides.0.shapes"`), and `<prefix>_batch` runs one `model/batch` (KitObjectModel
1.0) and saves unless `save: false`. That is no trial: what was not undone is also written when
the session ends or an unused kit closes, so that no edit is lost; `edit.undo` drops it.
Their argument schemas are generated from the kit's
`model.describe` once Kition has seen it (types and fields become enums; `describe: true` answers
the schema and its JSON Schema). Both go to the open editor's `model/*` (Kit UI protocol
section 7a) or to the headless kit's `model.describe`/`model.batch`, honour `draft` (a draft batch
needs the editor's `draft-model` capability and is refused otherwise, never run on the document)
and read-only documents. Every kit tool failure answers a structured error beside its message,
`{ code, message, index?, retryable? }`: the object model's `BatchErrorCode` (`invalid-op`,
`not-found`, `invalid-value`, `read-only`, `command-failed`) and `invalid-params`, `not-open`,
`draft-required`, `unknown-command`, `not-allowed`, `unsupported`, `unavailable`, `failed`. The MCP
server also serves documents as resources (`resources.rs`): `kit://<document>/describe` and
`kit://<document>/objects/<id>`, `<document>` the file's workspace path as one percent-encoded
segment, with `resources/list` (the documents open now) and `resources/templates/list`; no
subscriptions.

A kit's native editor is never embedded in a window over the tab: it would be
a second program with its own canvas and scroll bars, and could not share
Kition's menus, dialogs, or focus. Kition has no editors of its own on a kit's
engine; it loads a kit's engine from its package
(`public/kits/<kit>-ui/engine/`) only to make new files.

## 2. The Pieces

```text
kit repository (for example KitionAI/kition-photo, standalone)
  crates/<engine crates>          the kit's engine
  (git dependency) kition-base    KitionPkg/kition-base: KitDocument, export_kit_document!,
                                  testing::check_contract, host (lent files), raster
  bindings/wasm                   the kit's SDK (crate kition-<kit>-kit): its engine behind
                                  KitDocument, as WebAssembly
  bindings/headless               the headless Kit Protocol executable for the agent
                                  (crate kition-<kit>)
  web/                            the kit's own editor on @kition/base/editor; with the engine,
                                  the kit package (web/scripts/build-engine.sh, pnpm build)
  kit.json, agent/, cases/        the KHP manifest, the agent's guide and checks, the cases
  NOTICE                          credits the project the kit is based on, if any

  Two kits differ: kition-table has bindings/wasm and its headless executable in
  apps/kition-table; kition-html has its SDK in crates/kition-html-kit and its headless
  executable in apps/kition-html.

Kition (this repository)
  kits/modules.json               every kit engine: crate, module, class, and its contract-check edit
  public/kits/<kit>-ui/           the kit package: editor, engine/, kit-ui.json,
                                  model/schema.json (the KDM schema, when kit.json names one),
                                  agent/checks.json and agent/guide.md (KHP K17, when the kit has them)
                                  (not committed; scripts/build-kit-ui.sh <kit>, make kit-uis)
  public/kits/resources/          the files the kits share, their fonts first: each once, in a folder
                                  for its kind (fonts/) and named by its content (not committed;
                                  scripts/fetch-kits.mjs --resources)
  src/features/kits/kition/       KitFrame (the kit's editor in an iframe), the workspace
                                  host, and the Kit AI bridge
  src/features/kits/kition/createKitFile.ts  makes a new file with a kit's engine, which
                                  @kition/sdk/editor/engine loads in the page
  src/lib/kitCatalog.ts              the kits of this build, read from each package's kit.json
                                  before the app renders: package, engine, extensions, creates
  src/services/workspaceFormats.ts   what a file is: Kition's own formats, else the kit that
                                  edits or views its extension
  src/features/workspace/components/kits/kitEditors.ts
                                  the catalog as the workspace uses it: the kit of a format,
                                  the create menu's items (kits/menu.json: groups and order)
  scripts/check-kit-neutral.mjs      fails when Kition's own code names a kit (pnpm lint)
  scripts/check-kit-module.mjs       checks a built engine against the contract (pnpm check:kit-modules)
  crates/kition-kits/             copied from kition-base: kits found from their kit.json,
                                  the KHP agent tools, drafts, grants, kition-kits-mcp
  crates/kition-kits-http/        Kition's /v1/kits routes, the bridge's stream, /v1/mcp/kits,
                                  PUT /v1/kits/files for in-page saves
  crates/kition-agent/src/tools/kits.rs
                                  the agent tools, which drive the headless kit
```

Data flow for one open file:

```text
file --KitHost.read--> KitEngine (page) --postMessage--> kitEngine.worker
  ^                        |                               |  SDK document
  |                        | info after every change       |  render, renderArea,
  |                        v                               |  execute, inspect,
  +---- KitHost.write <-- save() bytes <-------------------+  commands, save, invoke
```

In Kition, `KitHost` is `KITION_KIT_HOST`: it reads `/workspace-files/<path>`
and writes through `PUT /v1/kits/files`. The agent edits the same file through
the headless kit and saves it. The tab notices the new version on disk
(section 6).

## 3. The SDK Contract (Kit Side)

Each kit repository adds `bindings/wasm` (the `kition-<kit>-kit` crate) on top of the
`kition-kit` crate, modelled on `bindings/wasm` in kition-photo:

```rust
use kition_kit::{KitCommand, KitDocument};

pub struct SketchDocument { /* the engine's session */ }

impl KitDocument for SketchDocument {
    fn open(name: &str, bytes: &[u8]) -> Result<Self, String> { /* … */ }
    // create, width, height, revision, dirty, render, render_area,
    // execute, inspect, commands, save, mark_saved
}

kition_kit::export_kit_document!(SketchDocument as "SketchDocument");

#[test]
fn keeps_the_kit_sdk_contract() {
    kition_kit::testing::check_contract::<SketchDocument>(&fixture(), "fixture.sketch", |doc| {
        doc.execute("line.add", serde_json::json!({ "from": [1, 1], "to": [20, 10] })).map(|_| ())
    })
    .unwrap();
}
```

- `crate-type = ["cdylib", "rlib"]`. The macro expands to nothing outside
  `wasm32`, so native `cargo test` needs no wasm-bindgen, and a kit never
  depends on wasm-bindgen itself. A kit's own extras (Photo's
  `selectionOutline`, Film's `audio` and `audioRate`) go in an
  `impl WebDocument` block (imported from `crate::__kition_kit_export`) with
  `#[wasm_bindgen(js_class = "<Class>", wasm_bindgen = kition_kit::wasm_bindgen)]`
  and `use kition_kit::wasm_bindgen::prelude::*`, and are reached from the
  page with `KitEngine.invoke`.
- No `unsafe`, no `unwrap`, `expect`, or `panic!`. Bad input returns an error
  (a `JsError` in JavaScript), never a panic, because a panic kills the worker.
- `examples/grid-kit` in kition-base is the smallest complete kit to copy. A
  kit does not depend on wasm-bindgen; the macro brings it.
- Engines that render whole frames (video, slides, pages) implement `render`
  and `render_area` with `kition_kit::raster` from one full-resolution frame;
  the results are contract-exact.
- Documents that name other files (a film project's media) read them with
  `kition_kit::host` (lent files, below).

The JavaScript class the macro generates (`KitModuleDocument` in
kition-base's `packages/kit-editor/src/engine/kitModule.ts`):

| Member | Meaning |
| --- | --- |
| `static open(name, bytes)` | Opens file bytes; `name`'s extension picks the format |
| `static create(name, width, height)` | A new document (for New, unless the module exports `createBlankDocument`, below) |
| `static contractVersion()` | The contract the SDK implements (now 1); Kition refuses newer ones |
| `width`, `height` | Document size in document pixels |
| `revision` (`u64`, a `bigint` in JS) | Moves with every change |
| `dirty` | Unsaved changes exist |
| `render(x, y, scale, width, height)` | RGBA8, straight alpha, of the area at (`x`, `y`) shown at `scale` screen pixels per document pixel. Below 1 it averages; above 1 it repeats exact pixels |
| `renderArea(x0, y0, x1, y1, width, height)` | RGBA8 of exactly that integer area averaged to exactly that size. When the area is k times the size, every output pixel must be the exact k × k box average (the canvas relies on it for seamless patches) |
| `execute(command, paramsJson)` | Runs an engine command, returns its JSON result; unknown commands and bad parameters are errors |
| `inspect()` | The document as JSON; must include `canUndo` and `canRedo`; the rest is the kit's own |
| `commands()` | JSON array of `{ id, title, menu: string[] \| null, shortcut, params, mutates, enabled }`. Kition builds the menus from `menu` and binds `shortcut` |
| `save(name?)` | The document as file bytes. It must **not** mark the document saved |
| `markSaved()` | Marks the last `save` as written. Kition calls it only after the file reached the disk |
| `free()` | Releases the document |

Beside the class, a module may export one optional function:
`createBlankDocument(name, width, height)`, with `create`'s arguments, returning a document of the
class. It is the document a person's New makes (the create menu, `useKitCreations`): Table's
starter table with empty records to type into. Kition calls it only there, and `create` when the
module has none; everything else that makes a document (a kit link's `create`, a project from a
clip, agents and the headless runtime) uses `create` (`createKitModuleDocument`).

Commands must include `edit.undo` and `edit.redo`; the shared frame's Undo and
Redo call them. They work in an undo scope (engine contract 2 E14a,
`KitModel 1.1` M12a): the one their optional `scope` parameter names
(`"person"` or `"agent"`), else the scope of the origin they run as. Kition's
agent runs its kit steps as origin `agent`, and its kit tools send every
`edit.undo` and `edit.redo` step with `{"scope":"agent"}`
(`crates/kition-kits/src/tools.rs`), so the agent's undo or revert takes back
only its own steps, never the person's. Shortcuts are written `Cmd+Shift+Z`,
`Alt+Backspace`, `F12`; `Cmd` means Control off macOS.

Prove the contract twice: `check_contract` in the kit's Rust tests, and the
built WebAssembly with `node scripts/check-kit-module.mjs --kit <kit>` after an
entry in `kits/modules.json`. `pnpm check:kit-modules` checks every built kit. A
third party checks any SDK with `--dir`, `--module`, `--class`, `--name`, and
`--edit`. A text format (`"text": true`, the Note kit's Markdown) has no bad
bytes: every byte sequence is a file of it, so the check opens any bytes
without a crash instead of expecting random bytes to be refused.

The kit package's build (`scripts/build-kit-ui.sh <kit>`, through the kit's
`web/scripts/build-engine.sh`) builds the engine into `engine/`. It needs
`wasm-pack` and a Rust toolchain new enough for the kit; kition-photo needs 1.95,
and the script handles macOS `rust-lld`'s library path. The output, about
20 MB for Photo, is not committed.

Lent files: `kition_kit::host::{size, read_range, read}` are synchronous.
the engine's worker answers them (kition-base's `packages/kit-editor/src/engine/lentFiles.ts`) with
ranged XMLHttpRequests against the workspace file server, cached in 1 MiB
chunks (256 MiB budget). Paths resolve against the document's folder, a
leading `/` means the workspace root, and nothing resolves above the root.
`KitHost.lend(path)` says where; `KITION_KIT_HOST` lends the workspace. The
runtime's CORS allows `Range` and exposes `ETag` and `Content-Range` for it.
Projects should name media relative to themselves (`../clips/a.mp4`) so they
stay portable.

The headless executable must also reload a document from disk when the file
changed since it read it and nothing is unsaved there. Otherwise the agent
edits a stale copy and its save overwrites the person's work. See
`PhotoHeadless::open` and `file_times` in kition-photo.

## 4. Kits In Kition (Standard 6.1)

A kit draws its own editor: the kit repository's `web/` app (React, on
`@kition/base/editor`) holds the ribbon, panels, canvas, and dialogs
next to the engine, and Kition shows it in an iframe and talks to it over the
Kit UI protocol (`kition-kit-ui/1`, kition-base `docs/platform/reference/ui-protocol.md`). Kition
keeps the shell: files, the workspace, the agent, the theme, the language, and
its own shortcuts.

Every kit draws on `@kition/base/editor`'s `EditorFrame`: a top bar with the kit's tabs
(File, Home, Insert, …, or a ported app's menus) and the document actions, and no file name
(Kition's tab names the document),
then the person's display mode: Menus (tabs open as drop-down menus or a
drop-down ribbon panel) or Classic (the full ribbon). Kition allows only these
two (`KitFrame` sends `ui.modes`): the mode menu lists them, Cmd+\ does
nothing, and until the person chooses an editable document opens in the kit's
own default (`kit.json` `ui.display`) when that is Menus (Board, CAD, Design, Film,
HTML, Mockup, Motion, Music, Note, Photo, Scene), else in Classic (also for a kit that says
Single line or names none); a read-only document opens in Menus.
`@kition/base/editor` keeps the choice per kit, steps a narrow Classic down to
Menus, and sizes for touch. Canvas kits pass a tool rail of flyout slots; side
panels sit right of the body. A kit declares its tabs as
`{ id, label, view?, ribbon?, menu? }` (`catalogTabs` and `commandMenuTabs`
build menu tabs).

- `scripts/build-kit-ui.sh <kit>` builds the kit's engine and editor into
  `public/kits/<kit>-ui/` with a `kit-ui.json` marker (`make kit-ui-<kit>`;
  `make kit-uis` for all of `KIT_UIS`). The package lists the fonts and other
  files it needs in `resources.lock.json` and holds none of them ("Files the
  kits share", below); it stays embeddable without Kition. It keeps its licence
  texts: the kit's `LICENSE` and `NOTICE`, and `THIRD_PARTY_NOTICES.txt`
  with the licence and notice files of every npm package the editor's Vite
  build bundled (`scripts/build-kit-editor.mjs` records them, so the kit's
  `build` script must stay `tsc --noEmit && vite build`) and every crate its
  engine links for wasm32 (`scripts/kit-package-notices.mjs`). The build fails
  when one of them ships no licence text. A kit whose
  `kit.json` names `model.schema` (K12) ships that file as
  `model/schema.json`: the schema its engine was built with. `@kition/sdk/embed`
  reads it for draft review and the agent's object-model calls, and
  `@kition/sdk/script`'s `openKitPackage` opens documents with it, before the
  schemas bundled in `@kition/sdk/script/kits`. The kit's `agent/checks.json` (its
  check catalogue) and `agent/guide.md` (its guide for models) travel the
  same way (KHP K17). A local build warns when the kit's `level` claims
  Agent-ready without them, and the kit's Package workflow refuses to publish
  it. kition-sdk's
  `packages/script/scripts/sync-kits.mjs` regenerates those bundled kits from
  the packages pinned in `kits/kits.lock.json`, and `--check` reports drift.
- Release builds use the published packages pinned in `kits/kits.lock.json`
  instead (section 4b); `make kit-fetch` puts the same ones in a development
  checkout.
- `src/features/kits/kition/KitFrame.tsx` mounts a package: the document's
  bytes, Kition's theme tokens and language, `host/read` and `host/write`
  through the workspace file API, paths confined to the workspace, a save
  (`host/write` in save mode) only of the frame's own document, new files
  and exports under unused names (a rendered movie arrives as `host/write` in
  export mode), `host/pick` (the person chooses a file, which Kition copies
  next to the document), `links/pick` (Kit UI protocol, capability
  `links-pick`: the person chooses existing workspace files in Kition's
  picker in link mode, which lists only visible files of the request's
  `accept`, never the document, and offers no import; nothing is copied, and
  the kit gets each file's path relative to its document's folder; not
  offered to a preview or a read-only document), Kition's shortcuts forwarded back (`HOST_SHORTCUTS`:
  Cmd+. opens the command palette from inside a kit, whose own Cmd+K stays
  the kit's; the other app shortcuts, with the combos the person gave them,
  are the kit's first and Kition's when no command of the kit has the key,
  `kitAppShortcuts.ts`; `kits/app-shortcut-keys.json` lists the keys kits have), and the Kit AI
  bridge forwarded to the frame as `ai/*`. Kition also answers `host/generate`
  with the person's models (`kitGenerate.ts`, `POST /v1/ai/generate`,
  `contracts/runtime/ai-generate.schema.json`) for the defined purposes of
  Kit UI protocol section 7j, `ai-field` and `rewrite` (the runtime
  puts its own rewrite instructions before the kit's prompt). It serves a
  kit's own purposes (`<kit>.<name>`, UI-G4) the same way, for every kit alike,
  recorded under the purpose the kit named, and `mountKit`
  refuses a purpose that names another kit and any other string
  (UI-G4). It answers `host/action` with its
  own actions (`kitActions.ts`: `settings.open`, which opens Settings where
  the person sets up AI); none is offered to a preview or a read-only
  document. Links (KitLinks 1.0
  section 5): `host/open` opens the workspace file a link names in a tab
  (`kitLinks.ts`: a path from the document's folder, or a bare name resolved
  to the nearest file of that name; the path decides, LR4, and only when it
  names no file does the link's `fileId` count, as a hint: an id the
  workspace's document index `.kition/data/index.json` gives an existing,
  visible file opens that file, a target renamed or moved within Kition, and
  any other id is ignored), at the link's view, and creates a
  missing one with the engine of a kit that creates its extension when the
  kit asks (`create`), else `not-found` or `no-kit`; `host/openUrl` opens an
  `https:`, `http:`, or `mailto:` address in the system's browser after the
  person confirmed it in a dialog that names the site, with its ASCII form
  for a non-ASCII host name (`KitOpenUrlDialog.tsx`, OP8). Neither is
  offered to a preview. A reply in AI Chat names a document, or a place in
  it, with a Markdown link to its workspace path and the view's members after `#` (`Decks/Launch.kslide#objectId=…`, `#slide=3`,
  `#sheet=Budget&cell=B4`; `agentDocumentReference.ts`), shown as a chip that
  opens the document there. Save as the kit's own format (Save as Kition Document
  with a `.docx` open): the kit writes the new file beside its document with
  `host.exportFile`, then sends `host/open` for the path it got (`link.path`,
  from the root with a leading `/`, placement `tab`); when that file is one
  the frame exported, with no edit since, and the same kit edits it, Kition
  shows it in the same tab in the document's place, as Save As does, and the
  Office file stays as it was last saved (`kitExports.ts`). Any other
  `host/open`, or placement `beside`, opens a tab as above. A change of the frame's file on disk (the desktop
  watcher) reaches the kit at once as `document/fileChanged` with the file's
  new stamp (`kitFileChanges.ts`). It mounts on the protocol's `ready`
  handshake, never the frame's `load` event, and abandons a mount its effect
  no longer needs.
- Writes go through `PUT /v1/kits/files`, and the runtime keeps the same
  rule: a save names the document its editor opened (`document`) and
  replaces only that file; any other write makes a new file and never
  replaces one. So one kit's editor cannot overwrite another file, of its own
  kind or of another kit.
- Files the kits share (kition-base `docs/standards/kit-resources.md`): a font two
  kits use is downloaded once and stored once. `kit.json` names the groups a kit
  needs (`resources`), and `resources.lock.json` beside it every file: its path, its
  sha256, its size, and the npm package it is in.
  - The files a kit cannot do without at first (`install: "kit"`) are in the app:
    `scripts/fetch-kits.mjs --resources` puts each into
    `public/kits/resources/<kind>/<sha256>.<extension>`, one time for all kits, and
    `--check` finds a missing one before a build.
  - The page gets a file from `GET /kit-resources/<kind>/<sha256>.<extension>`
    (`crates/kition-api/src/kit_resources.rs`): from `~/.kition/resources/`
    (`KITION_HOME`), which Kition's command line and the kits' programs use too; else
    from the app itself; else downloaded from npm, checked against the sha256, and kept
    there. A file no kit lists is `404`; one that cannot be had now is `503` with the
    reason, and the page asks again.
  - `KitFrame` gives the kit's editor that folder's address with `mountKit`
    (`resources`), signed for the folder and valid until the app is closed. In the web
    build it is the static folder `kits/resources/`.
  - Without a file a document opens and can be written in; what would store a wrong
    measure (an import, an agent's command, an export) waits for it, or is refused with
    the document unchanged. The shared editor tells the person.
- The fonts of the computer: a document that names a font installed on the computer is drawn with
  it, before the kit's own and the shared ones (Kit UI protocol `lend-fonts`, section 7o). `GET
  /v1/kits/fonts`, `POST /v1/kits/fonts/match` and `GET /v1/kits/fonts/{font}`
  (`crates/kition-kits-http/src/fonts.rs`) lend them; `KitFrame` gives them to the kit's editor and
  `KITION_KIT_HOST` to the engines Kition runs itself (`computerFonts.ts`). Only the faces a
  document names are read, and no answer names a path. A kit takes them when its engine has the
  font hooks (engine contract E9b).
- What a kit reads: `host/read` and `host/stamp` answer its own document
  (through `/workspace-files/`, wherever it is) and any other workspace file
  whose path has no hidden segment, through `/kit-files/`: the files beside
  the document and those its links name in other folders (film and motion
  clips, linked pictures, the files a kit linked with `links/pick`, such as
  a design's library files). Engines read lent files under the same
  `/kit-files/` root, given to them as a URL signed for that folder only
  (below). The runtime refuses every hidden path there, Kition's
  own store `.kition/` (other documents' KDM states and comment threads) among
  them, and links that lead into one or out of the workspace (rule LR2 of the
  host-capabilities proposal). `/workspace-files/` stays Kition's own.
- The runtime answers only callers holding this launch's API token
  (kit frame isolation, phase 1; `contracts/runtime/transport.schema.json`),
  because it can run commands as the person (the agent's). The desktop
  shell makes the token at launch and gives it to the main frame's bootstrap
  script only; `src/services/runtimeAuth.ts` takes it off `window` as the
  renderer loads and sends it as `Kition-Token` on every runtime request.
  URLs that carry no header (`<img>`, `EventSource`, a kit engine's lent
  root) are signed with it for one file or one folder and expire; a kit is
  never given the token. Requests without it get `401` before routing, so
  they change nothing; other origins, other `localhost` pages among them, get
  `403`. Trusted local clients read it from
  `data/api-token` in Kition's data directory, which only the person's
  account can read. Still open (closing it needs per-kit origins, CSP and a
  sandbox): a kit frame is same-origin with Kition's page, so a hostile kit page
  can reach the page's own requests through `window.parent` (for example by
  wrapping its `fetch`) and act with the token. The token closes the local API
  to everything that is not Kition's page: other accounts, other pages in
  the browser, and kits once they leave Kition's origin.
- Files beyond the document (KitFiles 1.0) go through file handles the
  runtime mints and keeps, under `/v1/kits/grants`
  (`crates/kition-kits/src/grants.rs`): a grant session per editor page,
  bound to its kit, the person, and its document, with the kit manifest's
  `files` lists (K15); handles (`fh_…`) bound to their session with `read`,
  `create`, or `write`; ranged reads; staged writes that commit atomically,
  where a `create` never replaces a file and a `write` needs the version it
  replaces; releases; and a grant log per session. Paths stay in the
  runtime, confined like `/kit-files/`. `KitFrame` serves the kit's
  `files/*` requests (KitFiles 1.2) through `@kition/sdk/host`'s grant table
  with the workspace as its storage (`kitionFiles.ts`):
  - `files/pick` opens Kition's workspace picker (`WorkspaceFilePicker.tsx`),
    which lists only visible workspace files and folders. In Kition Desktop
    its footer also opens the system's own dialog for every mode, starting in
    the workspace (`choose_kit_files`, `src-tauri/src/kit_files.rs`): files to
    open (several when the kit asks; a file outside the workspace is copied in
    beside the document first, as "Import from this computer" does), a folder
    (only one inside the workspace: a kit lists and reads only workspace
    files, FA8), or a place to save anywhere on the computer. A place outside
    the workspace stays in the desktop shell behind a token; the renderer
    knows it as a chosen-place reference (`.chosen/<token>/<name>`, which no
    workspace operation takes for a path) and writes it once, atomically,
    with `write_chosen_file`. No path of the person's machine reaches the kit
    or the page.
  - `files/reveal` selects a completed export in the system file manager. The kit
    can give the path its own `host/write` returned or a live handle it wrote.
    For a destination outside the workspace, the shell keeps a reveal-only
    receipt until the editor closes.
  - `files/print` prints the kit's PDF with the system's print dialog
    (`print_pdf`), for a kit whose manifest says `files.print`.
  - `files/openDocument` (capability `files-open`, FA19) opens a kit's bytes
    as a new, unsaved document in a new tab, in the kit of this build that
    opens their extension (`untitledDocuments.ts`, tab type `untitled`); its
    bytes stay in memory, and nothing is written until the person saves it.
    Its first save asks where in the picker, as Save As does; saved in the
    workspace, the tab becomes the file's tab (the kit opens again from the
    file), saved outside it, the tab is that file's and saves it there from
    then on. A file it would replace is named first, and is left as it is
    when it changed since the picker asked (since the answer of the system's
    dialog, which does not say which version it asked about). Closing the tab asks first (Save, Don't save, Cancel). A
    handle's file opens in its tab. Kition opens both placements as a tab (a
    Kition window is a whole workspace), and its tabs need no browser
    gesture, so a lapsed gesture changes nothing. Until it is saved, the
    document has no agent, history, or bridge. The SDK serves
    the request from the release that has KitFiles 1.2
    (kition-base `0c84cca`); with an older pin the kit does not see
    `files-open` and hides what needs it.
- File **Save As…** and the kit service `file.saveAs` use the workspace
  picker. The native menu (macOS only; Linux and Windows have no menu bar) asks the open editor to save its current state.
  The service accepts the kit's serialized bytes. Both open the chosen
  workspace file after writing it. Mod+P goes to the editor for printing.
- The kit's File menu shows the document rows Kition serves as host services
  (Kit UI protocol section 7k), for a workspace file only (not a past version
  or a document not saved yet), through the sidebar tree's own flows
  (`kitFileServices.ts`, `useKitFileActions.ts`): `file.new` opens the
  sidebar's + menu, `file.rename` and `file.move` ask in a dialog (rename
  prefilled with the kit's name, Move to with the tree's destinations) and
  then rename or move as the tree does, `file.reveal` shows the file in
  Finder or Explorer (the desktop app only), and `file.delete` asks, moves
  the file to the Trash and closes its tab, and `file.history` opens the
  document's version history (`done: false` when the document has none to
  show). Each answers `done: false` when the person cancels. Kition Desktop
  has no quick open or sharing, so it serves no `file.open` or `share.open`.
- Attachments (assets). In the workspace a document is unpacked: it refers to an
  attachment as `kition-asset:<sha256>` (lowercase hex of the bytes) and never holds
  its bytes; what is shared is packed. The bytes are in the workspace's asset store,
  `.kition/objects/sha256/<first two hex>/<hash>` with `<hash>.json` (`mime`, `size`),
  shared by every document and kit (`src-tauri/src/workspace/assets.rs`). The store
  computes the hash itself, writes an object once and never changes it, and reads back
  only bytes that still hash to their name. Kition serves the host services
  `asset.get` to every kit frame (a past version too), `asset.put` unless the document
  is read-only (`kitFileServices.ts`, `assetStore.ts`); the browser preview keeps
  assets in memory.
- File ▸ Send a Copy… (`file.sendCopy`, the desktop app, a workspace file) saves the
  editor, packs the file and asks where to save the package
  (`src-tauri/src/workspace/package.rs`, `kitPackages.ts`). The package is a ZIP in the
  file's own name and extension: `kition.json` (`{ "format": "kition-package/2", "kit",
  "document": "document/<file>" }`), `document/<file>` (the file's bytes as they are),
  `comments.json` (the document's comments part, `kition-comments/1`, when its role is
  `home`: the file's format has no place for comments, such as `.md`, `.html` or `.dxf`;
  a `mirror` part stays behind, since the file carries those comments),
  and `objects/sha256/<hash>` with `<hash>.json` for every asset it refers to (pictures,
  video and sound stored, not compressed again). The KDM state never goes along (the
  receiver rebuilds it from the file and the comments part), and neither does the history
  (the standard's optional `history/` is not written). Which assets: every
  `kition-asset:<hash>` in the file's bytes and in its stored KDM state
  (`.kition/data/<fileId>/state.bin`), whichever kit wrote them; one the store lacks is
  left out and the person is told. A text document (Kition's Markdown, plain text and
  HTML) leaves as `<name>.zip`: `<file>` with each reference written as
  `assets/<hash>.<ext>`, the assets in `assets/`, and `kition.json` (`"document":
  "<file>"`, `"assets": "assets/"`, and `comments.json` beside them), so any editor of
  the format shows the pictures once unzipped. Before a kit opens a workspace file, and
  when a file is imported, a Kition package (a ZIP whose `kition.json` names
  `kition-package/2`, or `kition-package/1`, which Kition wrote before and still reads but
  never writes) is unpacked: its assets go into the store (each verified against its
  hash, those the store has skipped), its comments part (checked like a stored one; one
  that does not read refuses the package) becomes the new document's data entry under a
  new file id bound to its path (`package::receive_comments`: no KDM state yet, so the kit
  opens the file alone and makes the threads again from the part, and its first save
  writes the real state), and the file becomes its document (a text package's links
  written back). When another Kition writes the store, a package with comments is left
  as it is. Nothing else is unpacked, a Word file or any other ZIP included. Only a
  document of Kition's own formats (a kit format whose `mime` is
  `application/vnd.kition.*`: `.kdoc`, `.ksheet`, `.kslide`, `.kboard`, ...) and a text
  document are packed: a document of another application's format (`.docx`, `.xlsx`,
  `.pptx`, `.pdf`, `.psd`) holds its pictures itself, so its copy is the file as it is,
  under its own name (`package::send_copy`), unless its comments live only in Kition (a
  `.dxf` or `.png` with a `home` comments part): then it is packed as `<file>.zip`.
  The package code is Desktop's for now; it belongs in kition-base, shared by every host.
- A kit editor's top bar has Ask Agent (`openAgent`), which opens the same
  Agent pane as the topbar's Open AI Chat (✦). While the tab in front is a
  workspace file whose kit editor is open, the topbar leaves ✦ out; it shows
  everywhere else, and while that editor is still opening or failed to open.
- The frame receives the person's comment identity in `document.comments`
  (`me`, `name`, `canComment`; there is no `othersReadOnly`).
  The display name comes from the operating system account. A signed-in
  account supplies its user id and, if the system name is unavailable,
  its account email. A local installation has a stable public author id.
  What the person may do to a comment is the kit's one rule by role
  (KitCommon CM-C12, in the shared comment commands): `@kition/base/editor`
  opens a writable document with the role `edit` (reply, resolve, delete and
  move any comment, change only their own comments' text) and a read-only one
  with `view`; Kition keeps no comment rule of its own.
- A past version the version history shows opens with `document.readOnly`.
  `@kition/base/editor`'s engine worker then refuses every edit (reason `read-only`) by
  its exported `READ_ONLY_RULES`, and the editor shows View only instead of
  Undo, Redo, and Save; a kit's own panels read it with `useReadOnly()`.
  Kition Desktop is single-user: no document is shared, so none opens
  read-only for a role.
- Kition's code names no kit (`scripts/check-kit-neutral.mjs`, run by
  `pnpm lint`). The kit catalog (`src/lib/kitCatalog.ts`) reads the `kit.json`
  of every shipped kit's package (`kits/kits.lock.json` names them) before the
  app renders; `kitEditorFor` in
  `src/features/workspace/components/kits/kitEditors.ts` answers the kit that
  opens a format, and `KitFilePane` shows its package. A development build
  without a kit's package does not know the kit: a file Kition previews
  itself (PDF and Office) shows the file preview, and a file only the kit
  knows is an unknown file.
- New files (the create menu, Film's "Edit in Film") are made in the page by
  the engine inside the package (`createKitFile`, the `engine` manifest of the
  entry), under an unused name, written through the host.
- The Kit UI protocol's host side (`mountKit`, KitFiles) comes from the npm
  package `@kition/sdk` (`@kition/sdk/host`, `@kition/sdk/protocol`), as do
  the Kit Data Model (`@kition/sdk/kdm`), the sync client
  (`@kition/sdk/sync`), the object model (`@kition/sdk/script`) and the
  extension host (`@kition/sdk/extensions`). `node scripts/sync-kit-host.mjs`
  copies from a kition-sdk checkout (and, for a revision that has Kition Base as its submodule, a
  kition-base checkout beside it) what no npm package ships, and
  `pnpm check:kit-host` fails when those copies drift from the one kition-sdk
  revision the script names (what Kition needs of them is changed in
  kition-base first, never here): kition-sdk's `kit.json`
  schema into `contracts/kit/kit.schema.json`, which the conformance suite
  checks manifests against, the other schemas of `contracts/kit/`, the
  Rust crates (`crates/kition-kdm`, the Kit Process Protocol's host side,
  `kition-kits` with the `kition-document-store` and `kition-office-core` it
  builds on, `kition-kit`, which the mock kit is built on, and of `kition-cli` the kit
  store alone), and the
  example extension the end-to-end tests install
  (`e2e/fixtures/extensions/title-case/`).
- Extensions and scripts (`KitExtensions 1.0`) work on open kit documents
  through the object model (`KitObjectModel 1.0`): `@kition/sdk/script` (the
  object model) and `@kition/sdk/extensions` (the extension host; its built
  worker runtime is `@kition/sdk/extensions/runtime`), which share the page's
  one KDM with `@kition/sdk/kdm` and `/sync`. The sandbox and
  panel pages (`@kition/sdk/extensions/sandbox.html` and `/panel.html`) are
  copied into `public/extensions/` (git-ignored) by `tooling/vite.config.ts`
  when the development server or a build starts, so the dev server, the
  end-to-end tests, the web build and the desktop bundle serve the installed
  package's pages. Settings >
  Extensions installs an extension from a workspace folder (with
  `extension.json`, one ES module, and its panels' HTML) or a zip of it into
  the app's own storage; its commands show in the command palette for the kit
  document shown now, next to "Run script", which runs a workspace `.mjs`
  file whose default export takes the same `ctx`. Each extension and script
  runs in a worker inside a `sandbox="allow-scripts"` frame on an opaque
  origin, reaches the network only at the origins it declares, and changes
  the document only with `model.write`. An extension's panels show in the
  palette too ("Show panel: …"); one opens as a side panel to the right of
  the kit's editor (`ExtensionPanelSlot` in `KitFilePane`), in a visible
  frame of the same kind with the extension's network origins, Kition's
  theme tokens, and a channel to the extension's worker; Kition's
  `frame-src` keeps it on its page. Before offering an editor with an object
  model to scripts and agents, Kition registers the editor package's
  `model/schema.json` with `@kition/sdk/script`. This keeps the schema on the
  same commit as the engine across SDK releases. `e2e/extensions.spec.ts`
  installs the example extension, runs its command and its panel, and runs
  scripts on Slide, Doc, Sheet, and Mockup documents. Kition sends the
  registered schema with the agent's object-model calls to an open editor
  (`kitBridgeModel.ts`) and with draft review, since `@kition/base/editor` answers the
  object model of an engine that does not describe its own schema only with
  one.
- A kit's development host (`web/dev.html`, `@kition/base/dev-host`)
  runs the editor without Kition, with an in-memory workspace; it can lend a
  folder of linked media. It is also the reference for other hosts.
- `e2e/<kit>-embedded.spec.ts` opens a file in each kit's editor through
  `e2e/helpers/embeddedKit.ts`, and `kit-bridge.spec.ts` drives the agent
  bridge against it. They make fixtures with the package's engine in Node and
  skip themselves when the package is not built.
- Web engines embed no Chinese face; kits that draw text export `addFont`
  (standard E9), and their editors ship Droid Sans Fallback from the
  `kition-resources` checkout next to the kit (`web/scripts/build-engine.sh`).
  Never Noto CJK or Source Han: the kits' asset rules forbid them.

### Open With in Finder and Explorer

The desktop build reads the bundled editors’ `formats` and the workspace viewer’s extensions
(`src-tauri/scripts/file-associations.mjs`). Finder lists Kition as an alternate handler.
The Windows installer adds Kition to each extension’s Open With list and removes its entries
on uninstall. Neither changes an existing default. Only a kit that declares an Office extension
can open it. A shared label in the file tree does not imply support for an older file format.

The shell queues file URLs from Finder and paths from Explorer until the workspace is ready.
A file in the active workspace opens in place. A file outside it opens where it is, in a tab of
its own, as any editor opens a file it is given: nothing is copied into the workspace, whatever
the file's size. The page gets a token for the file, never its path; the tab reads the file
through it when it opens and when the person reloads it, and saves back to the same file, and the
token ends when the tab closes. The shell compares the file's time and size with the version the
editor knows, and refuses a save over what another app wrote since; the editor then asks. Such a
tab is a look at one file: it is not in the tree, and it has no history, document store or agent.
Closing it asks first only when its editor has edits it has not saved. A format no kit of the build
opens shows in the read-only Viewer. A second request for the same file shows its open tab.

### Kition Desktop host actions

What a web editor cannot do itself and Kition Desktop can: printing to a chosen
printer, a command before a document closes, signing with the system's
identities, sending by mail, scanning, PDFs made by other kits, and an
administrator's defaults. They are host actions (Kit UI protocol section 7j:
`host/action` `{ id, params }`, each listed as the capability `action:<id>`), so
they reach a kit through today's `@kition/base` with no new method; a kit offers
the control for one only when the host lists it, and falls back (below) when it
does not. Every answer carries `done` and the action's own fields beside it.
Refusals are `-32000` with `error.data.reason` `not-allowed` (malformed
params), `no-gesture` (no transient user activation in Kition's page; a click
or key in the kit's frame gives it), `not-found`, or `failed` (the system's
error, in plain words). `bytes` are `ArrayBuffer`s. The renderer side is
`src/features/kits/kition/kitHostActions.ts`; the native side is
`src-tauri/src/{printing,signing,mail,scanning,policy}.rs`. None is offered to a
preview. kition-base is to take these definitions into its own documents (a
Kition platform set beside KitFiles); until then this section is their
definition.

| Action | Params | Answer | Offered when |
| --- | --- | --- | --- |
| `print.printers` | `{}` | `{ done, printers: [{ id, name, default }] }` | The desktop shell, and the kit's manifest says `files.print` |
| `print.options` | `{ printer }` | `{ done, options: { papers: [{ id, name }], trays: [{ id, name }], duplex: ["none", "long-edge", "short-edge"], color, defaults: { paper, tray, duplex, grayscale } } }` | As above |
| `print.submit` | `{ bytes, printer, title?, copies? (1-999), collate?, pages? ("1-3,5"), paper?, tray?, duplex?, grayscale?, orientation? ("portrait", "landscape") }` | `{ done, job }` (`job` the system's id, or `null`) | As above |
| `document.beforeClose` | `{ command, params? }`, or `{ command: null }` to withdraw | `{ done }` | A frame that saves its document (not read-only, not a document not saved yet) |
| `sign.identities` | `{}` | `{ done, identities: [{ id, name, certificate, chain: [] }] }` (DER bytes) | The desktop shell |
| `sign.digest` | `{ identity, digest, hash ("sha256", "sha384", "sha512"), purpose? }` | `{ done, signature, scheme ("rsa-pkcs1v15", "ecdsa"), encoding ("der", "p1363") }`, or `{ done: false }` when the person declined | The desktop shell |
| `mail.send` | `{ bytes, name, subject?, to?: [] }` | `{ done }` (the message opened) | The desktop shell |
| `scan.scanners` | `{}` | `{ done, scanners: [{ id, name, sources }] }` | The desktop shell |
| `scan.acquire` | `{ scanner?, source? ("flatbed", "feeder"), color? ("color", "gray", "bw"), resolution? (50-1200) }` | `{ done, images: [{ name, mime, bytes }] }` | The desktop shell |
| `convert.toPdf` | `{ multiple? }` | `{ done, files: [{ name, bytes }] }` (`done: false` when the person chose nothing) | Another kit of this build exports PDF |
| `policy.preferences` | `{}` | `{ done, preferences: {}, locked: [] }` | The desktop shell |

- **Printing.** The kit composes the PDF it prints (page range, n-up, page
  setup, annotations), shows its own print dialog with the printers and their
  options, and submits the job. Every value is checked against what the
  printer offers before it reaches the system. macOS and Linux go through CUPS
  (`lpstat`, `lpoptions -l`, `lp` with `media`, `InputSlot`, `sides`,
  `print-color-mode`, `orientation-requested`, `page-ranges`); Windows lists
  printers with PowerShell (`Get-CimInstance Win32_Printer`,
  `Get-PrintConfiguration`), offers A3, A4, A5, Letter, Legal and Tabloid and
  the automatic tray, and prints with Windows' own PDF renderer on a device
  context made from the driver's full device mode with paper, orientation,
  two-sided printing and grayscale changed. Choosing a tray by page size is
  one job per size. Without these actions (a browser, another host) the kit's
  dialog falls back to the system's print dialog (`files/print`). KitFiles
  FA11 says a host answers no printer names or settings, against
  fingerprinting; Kition answers them only to a kit whose manifest asks to
  print, from a gesture, for the person's own dialog, and FA11 is to say so
  when kition-base takes these definitions.
- **Before a document closes.** `document.beforeClose` names one of the kit's
  own commands (a PDF kit's "remove hidden information"). Kition runs it as
  its own change on the person's behalf (`ai/run` with `origin: "system"`,
  label `Before close`, no undo step) and saves, before the tab closes and
  before the window closes, quits or reloads; not when the person chose
  Don't save. A failure, or a minute without an answer, keeps the tab once and
  says why; closing again closes it as it is (`kitCloseHooks.ts`). A kit
  sends it when the person's preference changes. For sending, the kit makes
  the bytes it hands to `mail.send` and cleans them itself.
- **Signing.** The macOS keychain (smart cards and tokens the system knows
  included, `kSecAttrAccessGroupToken`) and the Windows certificate store
  (`Cert:\CurrentUser\My`, smart cards with a minidriver included). The kit
  builds the CMS signature around a digest it computed; the host signs only
  that digest, after the person confirmed it in Kition's own native dialog
  (the kit cannot answer it), and the private key never leaves the store.
  macOS signs with `SecKeyCreateSignature` (RSA PKCS#1 v1.5, or ECDSA DER);
  Windows with the store's key provider through PowerShell (`SignHash`: RSA
  PKCS#1 v1.5, or ECDSA as IEEE P1363 `r || s`, which the kit encodes as DER).
  Linux has no identities. Raw PKCS#11 modules (a token the system does not
  know) are not served: that needs the module's path from the administrator
  and a native PIN prompt; it is the next step, and the policy file is where
  the module path would go. In a browser the kit signs with a `.p12` file.
- **Mail.** A new message in the person's own mail app with the bytes
  attached; they address and send it. macOS uses the system's sharing service
  (`com.apple.share.Mail.compose`), Windows Simple MAPI (`MAPISendMailW` with
  its dialog), Linux `xdg-email`. The attachment is written to its own folder
  under Kition's cache (`mail/<id>/`), removed a day later. In a browser the
  kit offers only a `mailto:` link without the file.
- **Scanning.** macOS through Image Capture (local and network scanners;
  flatbed or document feeder, colour, gray or black and white, resolution),
  Windows through WIA's own scan dialog (one page), Linux through SANE
  (`scanimage`, `--batch` for a feeder). The pages come back as images the kit
  inserts as pages. Not yet run against a real scanner on any platform; in a
  browser the kit offers "insert pages from images".
- **PDFs made by other kits.** The person chooses workspace files another kit
  of this build makes PDFs of; that kit's engine opens each in a worker of
  Kition's page and exports it to PDF as its manifest's `agent.export` says
  (the convention of the agent's export tool, KHP A41), and the kit gets the
  PDFs' bytes (`convertToPdf.ts`). Kition names no kit: a Word file converts
  when the build has a kit that edits Word files and exports PDF.
- **Administrator's defaults.** `policy.preferences` answers the calling
  kit's entry of the policy file only an administrator writes:
  `/Library/Application Support/Kition/policy.json` on macOS,
  `%ProgramData%\Kition\policy.json` on Windows, `/etc/kition/policy.json`
  elsewhere (`{ "kits": { "kit.pdf": { "preferences": { … }, "locked": [ … ] } } }`;
  plain values only, 256 KiB at most). The kit applies them as its defaults
  and does not let the person change a locked one.
- **Out of reach at run time.** A "print to PDF" printer, PostScript to PDF
  (Distiller) and its job options are system drivers: a CUPS backend and PPD
  on macOS and Linux, a Windows printer driver (a v4 XPS driver or a port
  monitor) with a print processor. A web editor cannot install one, and
  Kition Desktop must not install drivers while it runs. They belong to an
  installer that runs with administrator rights: it would install the
  backend or driver, a PostScript interpreter (Ghostscript is AGPL, so it
  would be a separate download), and a hand-off that opens the printed PDF in
  Kition. None is built.

### The microphone

A kit that records calls `navigator.mediaDevices.getUserMedia({ audio: true })`, as in any browser:
the kit's frame has `microphone` in its `allow` (`KitFrame.tsx`), and its page is a secure context,
since Kition serves it from the app's own address. Who asks the person differs:

| Platform | Who asks | What Kition ships for it |
| --- | --- | --- |
| macOS | The system, once for the whole app, with the sentence in `src-tauri/Info.plist`. The person changes the answer in System Settings, Privacy & Security, Microphone | `NSMicrophoneUsageDescription` in `Info.plist`, and `com.apple.security.device.audio-input` in `entitlements.mac.plist` |
| Windows | WebView2's own prompt | Nothing |
| Linux | Nobody: WebKitGTK has no prompt, and refuses what the app leaves open | The app allows the microphone (`src-tauri/src/web_permissions.rs`) |

None of this tells one kit from another: every kit's frame may ask, and on Linux the answer is always
yes. A kit is an installed program that already runs with the person's rights, so the frame is no
boundary against it; a page with a document's own scripts is never shown in the main window with
access to the microphone (the sandboxed frames of extensions have none). What keeps recording honest
is the kit: it records only when the person starts it, shows that it is recording, and stops the
tracks (`track.stop()`) when it ends. `getUserMedia` fails with `NotAllowedError` when the person or the
system says no, and with another error when there is no microphone; the kit says which.

The microphone is the only device Kition asks for. On macOS it ships no usage sentence for the
camera, and on Linux it leaves every other request to WebKitGTK, which refuses the camera and the
screen. `pnpm check:desktop-assets` fails when the macOS sentence or the entitlement is missing. A
recording has not been made in a built app yet. The Linux app does not ship GStreamer's plugins,
which WebKitGTK records with; it uses the system's.

### The Table kit

`kit.table` (`KitionAI/kition-table`, package `public/kits/table-ui`) is a
normal kit: `.ktable` files open in its own editor in `KitFrame`, and its
engine and editor live in its repository. Kition has no table engine or
table editor of its own, and no feature that writes tables itself: a table
from files (one record a file, with AI fields) is the kit's own "New table from
files" (kition-table `web/src/fromFiles.ts`), which asks Kition only for the
model calls (`host/generate`).

### A project from another file

A kit says in its manifest which files of other kinds it starts a document
from (`kit.json` `imports`, platform K25). The file preview offers "Edit in
<kit>" on a file for every kit of the build that declares `project-from-clip`
for its extension (`KitImportButtons`): a new document of the kit beside the
file, named after it, with the file on a sequence
(`src/features/workspace/components/kits/kitImports.ts` runs the action's two
commands, `file.import` and `sequence.newFromClip`, in the new document's
engine). Nothing here names a kit; the Film kit is the one that declares it
today.

### A file's outline in the workspace tree

A kit whose documents have parts names the engine command that lists them in
its manifest (`kit.json` `outline.command`, platform K24). No kit declares one
today: Table's editor lists its tables and dashboards in its own sidebar, so a
table file shows no parts in the tree (owner 2026-12-03). The kit catalog
reads that (`outline`), and the workspace tree lets any such file expand. The
tree reads an expanded file's outline through `GET /v1/kits/outline?path=`
(`contracts/runtime/kits.schema.json` `outline`; `fetchKitOutline` in
`src/api/kits.ts`; `kition_kits::outline` asks the file's open editor, else
the headless kit), and again when the file is saved or changes. Each part is
`{ id, title, kind?, view }`; a click opens the file in its kit at the part's
`view` (`document.view` for a new editor, `document/reveal` for an open one;
`revealInKit` in `src/features/kits/kition/kitViews.ts`). Kition does not know
what a part is: every part has the same mark in the tree, and nothing here
names a kit (`src/features/workspace/lib/kitOutlineChildren.ts`,
`src/features/workspace/hooks/useKitOutlines.ts`). `pnpm test:ktable:e2e`
(`e2e/table-kit.spec.ts`) covers what Kition adds around the kit; the
editor's own behavior is tested in the kit's repository.

### The HTML kit

`kit.html` (`KitionAI/kition-html`, package `public/kits/html-ui`) edits `.html`
and `.htm` source with an HTML/CSS/JavaScript Rust/WASM preview. New > HTML creates
`Untitled HTML.html` through the Worker engine and the kit file API. Its source
editor and diagnostics live in the kit repository; Kition hosts it in `KitFrame`.
JavaScript runs in the shared Boa engine with DOM events, timers, and supplied
script/module resources. Preview clicks preserve live state; saves retain source
HTML. Missing resources and script errors are reported. Canvas 2D supports
paths, images, and solid text; selected option labels and live form values also
render. Shadow DOM, select popups, preview keyboard input, and complete browser
API compatibility remain unsupported. The Chrome comparison corpus documents
incomplete CSS/rendering fidelity.

Build locally with `scripts/build-kit-ui.sh html`; `make kit-dev` includes its
headless executable for the `html_*` agent tools. `e2e/html-embedded.spec.ts`
covers creation, editing, host saves, reopening, `.HTM`, resource isolation,
large source files, disk conflicts, timers, preview clicks,
Canvas images/text, selected options, and event cancellation in Chromium and WebKit.
The SDK registry marks HTML optional until its first package is published and
pinned. It uses engine contract 1; no KDM collaboration or agent drafts are
claimed. The editor uses the shared session's file-change and read-only rules.

### The Board kit

`kit.board` (`KitionAI/kition-board`, package `public/kits/board-ui`) is a
normal kit: `.kboard` files open in its own editor in `KitFrame`, and its Rust
engine (`kition_board_kit`, `BoardDocument`) and editor live in its
repository, published and pinned like every other kit. The create menu's Board
item makes an empty board with the engine in the page, and the agent's
`board_*` tools run on the headless `kition-board` for files no editor has open
(found from its `kit.json`). `e2e/board-embedded.spec.ts` (in
`make kit-e2e`) covers what Kition adds around the kit: opening, drawing,
saving through Kition, and creating a board; the editor's own behavior is
tested in the kit's repository. Kition has no board editor of its own.

### The Scene kit

`kit.scene` (`KitionAI/kition-scene`, package `public/kits/scene-ui`) is the
3D kit: `.kscene` files (a ZIP of the scene as JSON and each mesh as a binary
buffer) open in its own editor in `KitFrame`. Its Rust engine
(`kition_scene_kit`, `SceneDocument`) renders the viewport in software in the
worker; the document's size is the editor's viewport (`view.resize`), and the
view, shading, and selection are session state that never makes the file
dirty. It exports glTF/GLB, OBJ, STL, and PNG renders, and places glTF, OBJ,
and STL files into a scene. The create menu's Scene item makes the starter
scene (a cube, a light, and a camera) with the engine in the page, and the
agent's `scene_*` tools run on the headless `kition-scene`, with rotations in
degrees and Z up. `e2e/scene-embedded.spec.ts` (in `make kit-e2e`) covers opening,
editing, saving, and creating a scene through Kition.

### The Mockup kit

`kit.mockup` (`KitionAI/kition-mockup`, package `public/kits/mockup-ui`) is the
interface design and prototyping kit: `.kmockup` files open in its own editor in
`KitFrame`, on its Rust engine (`kition_mockup_kit`, `MockupDocument`) in the
worker; `.fig` and `.sketch` files open there read-only. The create menu's Mockup item makes `Untitled mockup.kmockup`
(one 1440 x 1024 frame) with the engine in the page, and the agent's `mockup_*`
tools run on the headless `kition-mockup` (`view.describe`, `file.check`, and
the object model's `model.*`). Mockup is on engine contract 2: a design is a
KDM state of schema `kit.mockup`, whose root type is `Design` and which names the
libraries a design uses as `Library` objects in `Design.libraries`, carried inside
the `.kmockup` file under `kdm/`, and the
editor lists the `kdm-state` capability (its KDM state also goes to Kition's
store, below). Its object model, whose schema Kition registers from the package's
`model/schema.json`, serves `mockup_query` and `mockup_batch`, in the open
editor through the Kit AI bridge and headless; workspace scripts use it too.
Through the headless kit a batch's model
operations reach the engine as a collaborator's changes (kition-base
`session::model::Exchange`), so the agent's undo takes back its commands but
not those. `e2e/mockup-embedded.spec.ts` (in `make kit-e2e`) covers opening,
editing, saving, and creating a design through Kition, and
`e2e/mockup-object-model.spec.ts` (in the CI sweep) the agent's object model in the open editor, and undo by scope. A design uses team
libraries from other `.kmockup` files: "Add library file…" asks Kition for a
file to link (`links/pick`), the design names it relative to its folder
(`../libraries/Design System.kmockup`), and the editor reads it and watches
its stamp through `host/read` and `host/stamp`, so a library published again
on disk shows as an update to accept; `e2e/mockup-embedded.spec.ts` covers
that flow, and `sdk_kits.rs` reads a design's libraries headless. Build it locally
with `scripts/build-kit-ui.sh mockup`.

### The Design kit

`kit.design` (`KitionAI/kition-design`, package `public/kits/design-ui`) is the
graphic design kit, for posters, covers, social posts, banners and cards:
`.kdesign` files open in its own editor in `KitFrame`, on its Rust engine
(`kition_design_kit`, `DesignDocument`) in the worker; the engine edits SVG files
too. A document is
pages of any size with texts, shapes, pictures and frames; `page.adapt` makes the
same design in another size, which follows the first. The create menu's Design
item makes `Untitled design.kdesign` (one 1080 x 1440 page) with the engine in the
page, and the agent's `design_*` tools run on the headless `kition-design`.

The earlier Design, which is Mockup now, wrote `.kdesign` files too (until Kition 0.2.2026122801), and only their
content tells them from today's. Kition never gives such a file to the Design editor, which would show an empty
page: opened by a person, it opens as a `.kmockup` copy beside it, with its comments, its newest versions (up to
256 MiB; the older ones, and any with pictures of their own, stay with the original, and the person is told) and
the libraries that have a copy too, and the file itself stays as it is. The copy has its name only once it is
whole and has all that. It names the file it was made of, by content and place (on this computer, and in its
workspace, by the workspace's id): the same file opens the same copy again, also after the workspace moved, and a
duplicate, in this workspace or another, or a file that was moved, gets a copy of its own. Where no copy can be saved beside the file,
the person can open it unsaved, without the versions, and choose where it goes. A file that nobody can read for
certain is an error, for neither editor. An agent is told that a person has to open the file first, or that Kition
cannot tell what the file is; the kits' tools ask before they open anything, and before they make something else of
such a file: a document from a template, a photo from a picture, a video from its sources.
The files that no kit of today opens (`.kvector`, `.klayout`, `.ai`, `.eps`, `.idml`) stay in the tree, and
opening one, from outside the workspace too, says so without reading it and shows where it is. Such a file has no
child pages: a folder with its name is a folder of its own. `kits/earlier-files.json` lists both kinds;
`crates/kition-workspace/src/earlier_design.rs` makes the copy.

### The Music kit

`kit.music` (`KitionAI/kition-music`, package `public/kits/music-ui`) is the
music kit: `.kmusic` files open in its own editor in `KitFrame`, on its Rust
engine (`kition_music_kit`, `MusicDocument`) in the worker. A song is tracks with
their instruments and effects, sections, patterns of notes, clips and recordings;
it exports WAV and MIDI files. The create menu's Music item makes
`Untitled music.kmusic` with the engine in the page, and the agent's `music_*`
tools run on the headless `kition-music`.

### The Note kit

`kit.note` (`KitionAI/kition-note`, package `public/kits/note-ui`) is a
normal kit: `.md` and `.markdown` files open in its own editor in `KitFrame`,
and its Rust engine (`kition_note_kit`, `NoteDocument`) and editor live in
its repository, published and pinned like every other kit. The
engine lays the note out, draws it on the canvas (a live preview: Markdown
shows on the caret's lines, tables as grids, pictures in place), and edits it
through its `text` tool; the editor is `@kition/base/editor`'s frame around that canvas, with
the table controls, panels, and find bar over engine commands, and a visually
hidden copy of the text for assistive technology (`note-text`, which specs
read too). Kition has no Markdown editor of its own: the editor, its display
modes, comments, export, and image paste are the kit's. The `markdown` format id is unchanged, so
`KIT_EDITORS` finds the kit by it. What Kition keeps around notes are host
features that go through the kit:

- The agent changes a note only with `note_run` (find its commands with
  `note_commands`): through the Kit AI bridge when an editor has the file
  open, and through the headless `kition-note` otherwise (found from its
  `kit.json`). As with any kit, its edits go to the open document, or, with
  **Draft first**, to a draft reviewed in `KitDraftReview` or
  `HeadlessDraftReview`. `document_write` and
  `apply_patch` refuse a note; `document_read`, `document_search`, and
  `document_list` read it as plain text.
- Creating a note from a template is a create-menu feature
  (`src/features/workspace/templates/`); the onboarding guides are ordinary
  `.md` files the kit opens.
- Search, the workspace tree, renames, bookmarks, recent files, and pinned
  tabs are workspace features and do not depend on the kit.

`e2e/note-embedded.spec.ts`, `e2e/note-history.spec.ts`,
and `e2e/note-table-widget.spec.ts` (the table
gate, `pnpm test:table:e2e`: the grid, the append buttons on the edge rails,
the column menu, cell editing, and undo, each checked in the saved file) cover
what Kition adds around the kit; they place the caret the way a person can on
a canvas (Find, then the arrow keys) and read the text from `note-text`
(`e2e/helpers/noteKit.ts`). The editor's own behavior is tested in the kit's
repository.

### The KDM state store

A kit that declares the `kdm-state` capability keeps its KDM state for a file in
Kition's store, `.kition/data/` under the workspace root, through the Kit UI
protocol's `kdmStateRead` and `kdmStateWrite`. The store is kition-base's
`kition-document-store` (`crates/kition-document-store`, copied by
`scripts/sync-kit-host.mjs`; its module comments are the reference), which
headless hosts use too; `src-tauri/src/workspace/docstore/` answers the page's
requests with it. It maps workspace paths to file ids (`index.json`; a random id Kition
gives the file, the key of its document data), so a KDM state follows its file
through a rename in the tree. A file renamed, moved or restored outside Kition,
whose path the index does not name, is recognised by its content
(the crate's `recognize.rs`, command `recognize_document`, asked before a new id is
given): each write records the bound file's SHA-256 and size in the manifest
(`meta.json`, `file`; hashed again only when the file's path or stamp changed),
and a document no existing file holds whose recorded content equals the file's
is bound to the new path (the newest written when several match). A document
whose file still exists never is: a file with its content is a copy, a new
document, so of two copies of a file renamed away the first opened gets the
document back. The file is hashed only for an unindexed path with a candidate
of its size; documents whose files went away are kept until the next workspace
open prunes them. For each document it keeps the
last written snapshot whole (`state.bin`, opaque bytes it never reads, with
the version the write named) and a manifest that names it by its hash, so a
crash reads as one of the written versions; a folder of another layout, or
one that does not read, reads as none, is never deleted, and a write to it is
refused, so the kit tells the person the state is not kept. With the snapshot it keeps the
document's comments part (`comments.json`, `kition-comments/1`, Kit UI protocol
UI-R8) in the same commit: a save's and a commenter's `kdmStateWrite` carry it,
a write without one deletes it, one that does not check
(`kition_kdm::comments_part::parse`) is refused, and `kdmStateRead` answers it.
Its `history.json` is the version
history on this device, each checkpoint with its own snapshot
(`states/<sha256>`, the same bytes once), which `src/features/history/` shows
and restores through the kit (`kdmState/restore`). A checkpoint keeps no
comments part of its own: its threads are in its snapshot, and the save after a
restore writes them back as the part. The history also compares two
states (`docstore/compare.rs`, command `compare_document_states`: two checkpoints,
or a checkpoint and `current`, the last saved state): a snapshot that is Kit
Data Model state JSON is compared object by object with `kition-kdm`'s
`diff_states` (objects pair by id, as one KDM state keeps them), and any other
snapshot is refused as `DOCUMENT_STATE_NOT_COMPARABLE`. A kit's File > Version
History (host service `file.history`) opens the same dialog for its document.
Only the Kition holding
`store.lock` writes; another Kition reads the store and says why it does not
write. Commits of several processes exclude each other by `commit.lock`, and
each commit gives the document's data a new generation: an editor's write names
the generation it read, and when another writer committed since, nothing is
written and the kit gets the protocol's `conflict`, reads the data again and
merges. The store is local and stays out of Git (its own `.gitignore`). It
holds user data, not a cache: losing it never loses text, since the workspace
file is the document, but it loses the version history, the object ids links
name, and the comments of files whose format cannot hold them. Opening a
workspace an older Kition used moves its store, `.kition/docs/`, to
`.kition/data/` once (the crate's `migrate.rs`: one rename, or a merge into an
existing store that keeps the newer copy of a document and leaves the older one
where it was); when the move cannot be done safely, both stay as they are and
the store opens read-only with a message saying why. The same opening deletes
what no Kition uses any more: `.kition/replicas/`, `.kition/drafts/` and
`.kition/dsh-reviews.json`. Attachments an older runtime kept in
`.kition/assets/` move into `.kition/objects/sha256/` when the runtime starts
(`kition-workspace`'s `AssetStore::merge_old_assets`). The browser preview
(no desktop shell) keeps no document data: KDM states and the index live in the
page's memory until it closes, and every KDM state write fails with
`DOCUMENT_DATA_NOT_KEPT` so the kit tells the person (`documentDataNotKept`,
document-data standard D18). The Note kit's model of a `.md` file
(schema `kit.note`, line endings, comments, identity, and merging a file
changed on disk) is in kition-note's `docs/architecture.md`, section 2.

The same history serves kits' checkpoints (Kit UI protocol section 7m,
`docstore/checkpoints.rs`, commands `list_kit_checkpoints`,
`find_kit_checkpoint`, `update_kit_checkpoint`, `delete_kit_checkpoint`,
`read_kit_checkpoint`). A checkpoint has an optional label (at most 200
characters) and description (at most 2000). A kit records one with its
KDM state write (origin `kit`); a label at the newest checkpoint's version names
that checkpoint and makes it the kit's (versions compare as the bytes the
writes named). A kit renames or deletes only checkpoints of origin `kit`.
Labelled checkpoints are never thinned for unlabelled ones (at most 200 of
those and 512 MB of their states, oldest first, autosaves before others) and
have their own cap of 1000; a document whose state is larger than 16 MB
records unlabelled checkpoints only at the person's saves. `history.json`
keeps versions in base64, as kits get them; `host/checkpointRead` answers the
checkpoint's own snapshot. `KitFrame` passes both to `mountKit` on the desktop shell
(`src/features/kits/kition/kitCheckpoints.ts`, which confines every call to the
editor's own document); a preview and the browser preview are offered neither.

Before an agent's write that saves an open document (a live `run`, a `batch`
with `save`; never a draft's), the Kit AI bridge saves the document first when
no checkpoint holds its version now (`checkpointBeforeAgentWrite`): the
person's unsaved edits, or a file opened and not saved since. So an agent's
turn has a "before" apart from its own saves (origin `agent`), which AI Chat's
changes card compares and puts back (`src/features/agent/lib/agentTurnUndo.ts`).
An edit the agent makes with the document closed goes through the headless kit
and records no checkpoint.

A kit's view state of a document (section 7n: the page, zoom, panels) is the
person's, not the document's, so it is not in the store: it is in the app's
own data, `<app data>/view-state/<workspace key>/<fileId>.bin` (the workspace
key is the first 32 hex digits of the SHA-256 of the workspace folder's path;
the file is the JSON's length, 8 bytes little-endian, the JSON object, then
the bytes), at most 256 KB of JSON and 16 MB of bytes, written whole
(`src-tauri/src/workspace/viewstate.rs`, commands `read_view_state` and
`write_view_state`). It follows the file through renames by its document id;
a missing or damaged file reads as none.

## 4b. Kit Packages And npm

Kition ships every kit's package inside the app. The sixteen packages add about
230 MB compressed; the renderer is embedded in the
executable with brotli, so the installer and the installed app grow by about
that much, and every app update downloads it again.

A kit package is also the kit's SDK deliverable: the same `<kit>-ui` folder is
what another application embeds. A web page embeds it with kition-sdk's
`@kition/sdk/embed` (`KitionEmbed.mount`, capability set `KitEmbed 1.0`; see
kition-sdk's `docs/platform/reference/embed.md`): the page serves the extracted package from an
origin of its own and keeps documents in its own storage. Kition consumes the package the way any other host
would, through `@kition/sdk/host`, so it never builds kits in its release.

Kit versions are distributed as npm packages, so they download from npm's
mirrors (registry.npmmirror.com) where GitHub is slow or unreachable. The
names and contents are kition-base's contract (`tools/kit-npm.mjs`); per kit
version (`version` in the kit's kit.json), beside the kit index `@kition/kits`
that kition-sdk builds from their metadata:

| Package | Holds |
| --- | --- |
| `@kition/<kit>` | the folder `<kit>-ui/`: the kit's package (editor, engine, and `resources.lock.json`, the list of the fonts and other files it needs), which Kition ships in `public/kits/` |
| `@kition/resource-<kind>-<group>` | the files of one group the kits share (`@kition/resource-fonts-inter`), with their licence; its version is its own, and a kit's lock names it |
| `@kition/<kit>-<platform>` | `kit.json` and the headless executable `kition-<kit>` (`.exe` on Windows) at the package's top, for darwin-arm64, darwin-x64, linux-arm64, linux-x64 and win32-x64 (npm `os`, `cpu`, and `libc` on Linux) |

Each package.json has a `kition` field (`kit`, `id`, `name`, `version`,
`role` `ui` or `headless`, `platform`, `protocol`, `extensions`, `views`, and
`build`: the kit, kition-base, kition-tessera and kition-resources commits it was
built from). A version is published once and never replaced; its integrity
is npm's `dist.integrity` (SHA-512 of the tarball).

- **Publishing** runs on GitHub, never on a developer machine. Each kit
  repository has a Package workflow (`.github/workflows/package.yml`, started
  by hand with `gh workflow run package.yml -R KitionAI/kition-<kit>`) that
  calls Kition's reusable `.github/workflows/kit-package.yml` with the kit's
  name and the repository's `NPM_TOKEN` secret, and grants it
  `id-token: write` for npm provenance. Every package of a version is built
  from the commit the run was started on.
- **The plan**: the `plan` job reads `version` from kit.json at that commit,
  asks https://registry.npmjs.org which of that version's six packages it
  lacks (kition-base's `tools/kit-npm-package.mjs missing`), and plans to build
  only those (`node scripts/kit-package-build.mjs plan`). When npm has every
  package, nothing is built. A version is one build: when npm has some of its
  packages and lacks others, the ones it has must name the run's commit in
  `kition.build.commit`, or the run stops before building anything (re-run
  the run that published them, or bump the version).
- **The package**, when npm lacks `@kition/<kit>`: the `package` job
  checks out the run's commit beside Kition, kition-base, kition-tessera and
  kition-resources (main), and runs `scripts/package-kit.sh <kit> <out-dir>`: it
  builds the package with `scripts/build-kit-ui.sh` (machine paths in the
  engine remapped), refuses a `level` its agent files do not back, and writes
  and packs the npm package with kition-base's `tools/kit-npm-package.mjs ui`
  and `pack` (the `<kit>-ui` folder without the local-build stamp, and the four
  commits in `kition.build`; `pack` checks the tarball holds exactly the
  folder's files).
- **The headless executables**, for each platform npm lacks: the `headless`
  jobs build `kition-<kit>` (`cargo build --locked --release -p kition-<kit>`)
  exactly as kition-sdk's release builds its published kits' executables (its
  `.github/workflows/release.yml`, job `executables`): the same runners and
  targets, Linux linked against the glibc 2.17 floor with cargo-zigbuild and
  checked with kition-base's `tools/glibc-floor.mjs`, the fonts of the kit's
  `tools/scripts/fetch-fonts.sh` when it has one (`KITION_RESOURCES_DIR`,
  `KITION_RESOURCES_REQUIRED=1`), else kition-resources beside the kit. On its own
  platform the executable must answer `kit.initialize` (kition-base's
  `tools/kit-handshake.mjs --record`) with its kit.json's id, version and
  protocol (`node scripts/kit-package-build.mjs check`) before kition-base's
  `tools/kit-npm-package.mjs headless` writes its package folder. The folder
  travels to the publish job as a tar, which keeps the executable's mode, and
  is packed there, on Linux (kition-base's `pack` runs npm, which it cannot
  start on Windows). A platform that fails does not stop the others.
- **Publishing**: the `publish` job packs the headless folders, checks that
  every tarball is a package this run planned
  (`node scripts/kit-package-build.mjs publish-plan`), and asks the registry
  about each (`tools/kit-npm-package.mjs state`): a version npm holds with
  other bytes stops the run before anything is published. Then it publishes
  every package without waiting: `publish` runs
  `npm publish --access public --provenance`, `published` (npm has the same
  bytes) skips it, and npm refusing a version it already holds (an earlier
  run published it, not shown yet) counts as published. Only then does it
  wait (`node scripts/kit-package-build.mjs wait`): every 30 seconds, for at
  most 40 minutes (`VISIBLE_WAIT_MINUTES`), until npm shows every package
  with its bytes, the metadata of that exact version and its tarball. npm
  shows a new package name's first version only minutes later (until then
  its placeholder `0.0.0-stage`; up to 24 minutes for an editor package). At
  the limit the job fails naming the packages not shown yet: they were
  published, and re-running the job publishes nothing again, it only waits
  and checks their bytes. The job summary lists each package as already
  there, or published and when npm showed it. Nothing is published unless
  every package the plan wanted was built: a failed platform or package job
  skips the `publish` job, so a build failure never leaves a version half
  published. Running Package again, or re-running the run's failed jobs,
  builds only what npm does not show and publishes only what npm still
  lacks, which also completes a version npm stopped partway through
  publishing. After a wait that timed out, re-run the failed `publish` job
  rather than Package: Package builds again each package npm does not show
  yet, and when that build's bytes differ from the published ones the wait
  stops with an error (npm keeps the first; nothing is replaced).
- **The rehearsal scope**: the reusable workflow's `scope` input (default
  `@kition`) is exported as `KITION_NPM_SCOPE`, which kition-base's tools and
  `scripts/lib/kitNpm.mjs` read. The rehearsal scope `@kitionstage` names the
  packages the same way, `<scope>/<kit>` and `<scope>/<kit>-<platform>`,
  publishes with the secret `NPM_TOKEN_STAGE`, and asks npmmirror for no copy;
  pinning and fetching with that variable set read that scope's packages.
- **Runner pools**: one organization runs at most five macOS jobs at once,
  and a version needs two per kit (darwin-arm64, darwin-x64). The runner
  pools of the kit CI (section 4c) also hold a Package workflow,
  `.github/workflows/package.yml`, a copy of `scripts/kit-package-pool.yml`,
  which calls `kit-package.yml` with the kit's repository and a commit of it
  (inputs `repository` and `ref`) and, unless told to publish, as a dry run
  (`publish: false`: everything is built, packed and checked, npm is asked
  what it would publish, nothing is published, no npm token is passed). A
  kit's own Package run then takes such a build: its plan looks for a
  successful pool dry run named `package <kit> <commit> dry-run` of exactly
  its commit whose artifacts hold every package it wants
  (`scripts/kit-package-prebuilt.mjs find`); the package and headless jobs
  download them instead of building, check each (name, version,
  `repository.url`, `kition.build.commit`, kit.json, the executable's format;
  on a runner of the platform also the glibc floor and the handshake, while
  the macOS packages are only checked, on ubuntu-latest), and the publish job
  publishes them with provenance as above. A download or check that fails
  fails the job; delete the pool run's artifacts to have the next run build
  everything itself, as it does whenever there is no such pool build. **The
  npm provenance of such a package names the kit's own Package run in
  KitionAI/kition-<kit>, which checked and published it, while its bytes were
  built by the pool run of the same commit and the same reusable workflow.
  That pool run is named in the publishing run's notice and job summary (pool
  repository, run number, and each package's SHA-256), not in the package.**
  `scripts/kit-package-pools.sh build <kit>...` starts the pool builds of the
  kits' origin/main in the least loaded pools, `publish <kit>...` starts each
  kit's own Package run once its pool build passed, and `status` and `wait`
  follow both. They refuse a kit whose origin/main is not its local main, a
  kit with a Package run queued or running anywhere, and a version npm
  already has. A pool may also publish by itself (`dispatch --publish
  --no-provenance`, input `provenance: false`, its repository secret
  `NPM_TOKEN`), then **without provenance**: npm accepts provenance only from
  the repository package.json names, KitionAI/kition-<kit>.
- **Pinning**: `node scripts/pin-kits.mjs <kit>[@<version>]...` (or `--all`)
  reads the registry's metadata of the kit's editor package in the scope
  `KITION_NPM_SCOPE` names (default `@kition`) at that version, or its
  `latest`, and of its headless package for every platform npm has at that
  version (each must name the editor's commit), downloads each tarball once
  to check it has npm's integrity and to record its size, and writes the
  kit's pin into `kits/kits.lock.json`. A platform npm lacks is named and
  left out; a registry that cannot be asked about a platform fails the pin.
  `--dry-run` prints the entries and writes nothing; `--lock <file>` writes
  another lock file. A pin names no package: the names come from the kit (its
  key) and `scope`:

  ```json
  "note": {
    "scope": "@kition",
    "version": "0.1.0",
    "commit": "<40 hex>", "sdkCommit": "<40 hex>", "tesseraCommit": "<40 hex>", "fontsCommit": "<40 hex>",
    "editor": { "integrity": "sha512-<base64>", "size": 12345678 },
    "platforms": {
      "darwin-arm64": { "integrity": "sha512-<base64>", "size": 9876543 },
      "linux-x64": { "integrity": "sha512-<base64>", "size": 9876543 }
    }
  }
  ```

- **The registries**, for pinning and fetching, in kition-base's and the
  `kition` command's order (`scripts/lib/kitNpm.mjs`, `registries`):
  `KITION_NPM_REGISTRY` (one address or several, comma-separated), then
  `@kition:registry` in `~/.npmrc`, then `npm_config_registry` or the
  `registry` in `~/.npmrc`, then https://registry.npmjs.org/, then
  https://registry.npmmirror.com/. The first that answers wins; a registry
  that fails, lacks the version, or serves other bytes is skipped for the next.
- **Fetching**: `node scripts/fetch-kits.mjs` (`make kit-fetch`) downloads each
  pinned editor package's tarball
  (`<registry><package>/-/<name>-<version>.tgz`), checks its integrity and size
  against the lock, checks it holds only `package/package.json` and
  `package/<kit>-ui/` and that its package.json is the pinned package, version
  and build, checks the extracted `kit-ui.json` (kit id, version, commit), and
  only then puts `<kit>-ui` into `public/kits/`. Each fetched package gets
  a stamp, `<kit>-ui/.kition-package.json` (the pin's scope, version, editor
  integrity and commits);
  `scripts/build-kit-ui.sh` stamps a local build instead, so a package whose
  stamp is missing, local, or differs from the lock is fetched again even at
  the pinned version (`KITION_KEEP_LOCAL_KITS=1` keeps local builds of the
  pinned version and commit), and `--check` and the release build's
  `dist/kits` check report it. `--check` only compares. `--lock <file>` reads
  another lock, `--kits-dir <dir>` puts the editors elsewhere, and
  `--headless <dir>` also downloads every platform package a pin names,
  checked by integrity, size, name, platform and commit, into
  `<dir>/<kit>-<platform>/` (the app ships none: a person downloads one in Settings › Kits);
  `--platform <platform>` limits it to one platform, which every pin must name.
  A lock entry that is not such a pin is refused, naming what to pin.
- **Testing the pins**: CI's job "Pinned kits through their headless
  executables (linux-x64)" fetches the pinned packages with
  `--headless <dir> --platform linux-x64` (cached by the lock file's hash),
  sets `KITION_KIT_<KIT>_BINARY` for each kit, and runs
  `cargo test -p kition-kits -p kition-kits-http --test sdk_kits --test mcp_routes`
  with `KITION_REQUIRE_KITS=1`, under which a kit whose executable is not found
  fails the test instead of skipping it. A new pin whose kit cannot read a
  fixture or refuses a command the tests send turns CI red. Without the
  variable, a developer's run skips the kits it does not find, as before.
- **Releasing**: Kition's release workflow (a public repository, so its CI is
  free) fetches the packages, checks every engine against the contract
  (`pnpm check:kit-modules`), runs the kit e2e specs in its sweep, and fetches
  them again for every platform's desktop build.
  `src-tauri/scripts/build.mjs` refuses an rc or stable build unless every kit
  in `kits/modules.json` is pinned and in `dist/kits/` as pinned.
- The packages carry minified JavaScript and WebAssembly without source maps
  or debug names, so shipping them does not publish kit source.

## 4c. Kit CI

The kit repositories are public, so their tests run on GitHub-hosted runners for free; a
developer's machine only compiles (fmt, `cargo check -p` on the touched crates, typecheck).

- **The workflow**: each kit's `.github/workflows/ci.yml` (written by
  `node scripts/kit-ci-install.mjs <kit>`) calls `.github/workflows/kit-ci.yml` here. It runs on
  pushes to `ci/**`, on pull requests, by hand, and nightly on `main`. Jobs: `plan`
  (`scripts/kit-ci-plan.mjs` lists one test job per `test`/`test:*` script of `web/` and the
  root, skipping `test:ci`, `test:ci:full` and scripts that only chain other scripts), `build`
  (the engine and `pnpm build`, shared as the artifact `engine`), `rust` (fmt and clippy
  `--keep-going`, each run to the end), `rust-tests` (what `cargo test --workspace` runs, in one
  to four jobs by the kit's number of integration tests: `scripts/kit-ci-rust.mjs` puts every test
  program in exactly one, and each runs to the end so one run reports every failure), `rust-xtask`
  (the kit's `cargo xtask ci`, less the fmt, clippy and tests that the jobs beside it run),
  `vocabulary`
  (kition-base's `tools/vocabulary.mjs --kits <kit> --check` against the known findings of
  kition-base's `main`, `tools/vocabulary-known.json`: a stored field, command parameter or read
  output that breaks the kits' one vocabulary and is not known fails it; it reads the commands from
  the engine `build` made; rules that compare kits run in kition-base's nightly
  vocabulary workflow), `layers` (kition-base's `tools/check-kit-deps.mjs`, which fails when a
  manifest, a lock, a tool or a test of the kit takes anything of Kition above kition-base: another
  kit, or the SDK; and its
  `tools/check-readme-formats.mjs`, which fails when the README's formats table and `kit.json`
  name different extensions; a change of text alone runs that one too), `khp` (below), and the
  test jobs. The
  checkout (`.github/actions/kit-checkout`) puts kition-base, kition-tessera and kition-resources
  next to the kit, as the kits' scripts expect (Cargo reads kition-base through git; the editor's
  `@kition/*` packages come from npm through the kit's lockfile). The test jobs set
  `PLAYWRIGHT_NO_UA_PLATFORM=1`: otherwise Playwright's WebKit reports a Mac `navigator.platform`
  on Linux and editors expect Cmd shortcuts where the tests press Ctrl.
- **KHP check** (job `khp`): the Kit Harness Protocol's own checker, `khp check` from
  `kitharness/kitharness` at the commit `KHP_CHECK_REF` of `kit-ci.yml` names, runs on the kit's
  debug executable behind the `kition-kits-mcp` of the kition-base commit the kit's `Cargo.lock`
  pins (built once per commit and cached), at the level `kit.json` claims and with its probes.
  It runs for a kit whose `level` is above `basic`; a basic kit opts in with `"khpCheck": true` in
  its `.github/kit-ci.json`. From `agent-ready` on every server runs with the network denied
  (`unshare --net`), which the job allows on the runner and tries first. The report is in the
  run's summary, and in the evidence (`evidence-khp`) when it fails.
- **Rust caches**: each Rust job restores the `target/` an earlier run saved (one key per job, and
  per kit in a runner pool) and saves a new one when `Cargo.lock` or a manifest changed. Before the
  build, `.github/actions/drop-old-sdk-builds` removes the kition-base builds that are not of the
  commit `Cargo.lock` pins: else every new pin would add one to the cache, until a runner's disk is
  full. A lock that changed anything else keeps them. `kit-package.yml` does the same. The KHP check
  reads the `rust-tests` cache.
- **Disk**: the Rust jobs and the KHP check print the runner's free disk before they restore a cache
  and, while it is less than the job needs (70 and 20 GB), delete tools of the runner that no kit
  uses, one after another (`.github/actions/free-disk-space`). The Rust jobs print what is left after
  the build: raise or lower the number by that.
- **Text-only path**: a push to `ci/**` or a pull request whose every changed file (against the
  merge base with `main`) is on the text-only list skips `build`, `rust`, `vocabulary`, `layers` and the
  tests; a `Text only` job checks instead that the files are UTF-8 text and that
  `git diff --check` is clean (no conflict markers, no trailing whitespace), and the run ends
  green in about a minute.
  The list lives in one place, `scripts/kit-ci-plan.mjs` (`isTextOnlyPath`, with its tests):
  Markdown at the root, directly in `.github/` and under `docs/`, except `docs/attribution.md`,
  `docs/format.md`, `docs/parity/`, `docs/features/`, `generated/` and test-like folders (`cases`, `conformance`,
  `expected`, `fixtures`, `tests`, `testdata`, `samples`, `corpus`, ...); `.claude/`; `LICENSE*`
  and `NOTICE*` at the root; `.github/CODEOWNERS` and `.github/ISSUE_TEMPLATE/`. Markdown
  anywhere else is read by some kit's build or tests (crate READMEs compiled in as doctests,
  `agent/guide.md`, `conformance/*.md`, fixtures), so it takes the full run. So does every
  other file, a symlink, an empty change (a branch equal to `main`), and the nightly and
  hand-started runs. A commit that rewords a case's `intent` (a `.yaml` under `cases/`) or a
  comment in a `.rs` file is not text-only. `scripts/kit-ci.sh push <kit> --full` (or
  `KIT_CI_FULL=1`) forces the full run of a text-only change: once the push's run is planned
  text-only, it starts the workflow by hand (`workflow_dispatch`, always full), which cancels
  the text-only run and, as the newest run of HEAD, is the one `wait`, `status` and `land` read.
- **Per kit**: `.github/kit-ci.json` may `exclude` jobs that cannot run on a hosted runner (say
  why in the commit), set `maxParallel` (default 6), and ask for the KHP check (`khpCheck`).
- **Concurrency**: the organization's plan allows 20 concurrent jobs across all repositories (5 on
  macOS). One kit's run holds at most 14 (build, rust, rust-xtask, 4 rust-tests, khp, 6 tests); further
  runs queue. Runner pools
  (below) add 20 per pool organization.
- **The loop** (`scripts/kit-ci.sh <command> <kit>`): commit on `main` locally; `push` sends HEAD
  to `ci/agent` (a newer push cancels the older run); `wait` follows the run with one API request a minute (`KIT_CI_POLL`), since many kits wait at once and the API allows 5000 requests an hour; on failure,
  `failures` writes the jobs' results, the log lines before each error, each failed test job's
  runner diagnostics (below) and log (`job-<id>.log`), and the evidence (`test-results`,
  `playwright-report`, `kit-ci-diagnostics`) under `$TMPDIR/kit-ci/<kit>/<run>/`; fix and push again;
  `land` fast-forwards `origin/main` to HEAD only when HEAD's run passed, then deletes
  `ci/agent`. `wait`, `status` and `land` say "text-only" for a run of the text-only path. Rerun a flaky-looking failure once with `gh run rerun <run> --failed` before
  changing code. `land <kit> --dry-run` makes every check of `land` and pushes nothing.
- **Runner diagnostics** (for a test that fails without saying why, such as a WebKit page that
  closes by itself): while a test job runs, a background loop writes memory, swap, load, memory
  pressure and the three largest processes every 5 seconds (`memory.log`), and Playwright's
  browser log (`DEBUG=pw:browser`: launches, the browsers' stderr, how each browser process
  exited) goes to one file per Node.js process (`pw-browser-<pid>.log`), through a preload in
  `NODE_OPTIONS`; none of it reaches the job log. When the job fails, it records `free`,
  `nproc`, `df`, `uptime`, the largest processes, the kernel log (the last 200 lines of `dmesg`,
  its out-of-memory and crash lines, `journalctl -k` and systemd-oomd), prints them as folded
  groups and a few `kit-ci-diag` lines (peak memory, the OOM killer's lines, crashes, browser
  exits), and adds them to the evidence as `kit-ci-diagnostics/`. `failures` repeats the
  `kit-ci-diag` lines under each failed job. A green job prints and uploads none of it.
- **Runner pools**: a run counts against the concurrent jobs of the organization that owns the
  repository it runs in, so another organization with one public repository adds 20 jobs. That
  repository (written by `node scripts/kit-ci-runner-repo.mjs <dir>`: no source, a README, the
  LICENSE, and one `.github/workflows/<kit>.yml` per kit) has workflows started by hand with the
  input `sha`; each is named `<kit> <sha>`, cancels the older run of the same kit, and calls
  `kit-ci.yml@main` here with `repository: KitionAI/kition-<kit>` and `ref: <sha>`, so it tests
  the kit's commit on the pool's runners. A pool run reads only public repositories, so it needs
  no secret and no KitionAI permission; it is always a full run, its Rust caches carry the kit's
  name (one pool repository holds all 16 kits' caches), and its artifacts, the failure evidence
  included, live in the pool repository. Every run, at home or in a pool, names what it tested:
  the plan job's log line `kit-ci-tested <repository>@<sha>`, the summary's first heading and the
  artifact `tested` (`tested.json`). `scripts/kit-ci-pools.json` lists the pools
  (`{ "pools": [{ "repo": "<org>/<repo>" }] }`); while it is empty, `kit-ci.sh` does exactly what
  is described above. With pools, `push` still pushes HEAD to `ci/agent`; a text-only change
  (decided locally with `scripts/kit-ci-plan.mjs` against the merge base with `origin/main`)
  stays at home, where the kit's own run is the text-only path. Otherwise it counts the queued
  and running runs of the KitionAI kit repositories (home) and of each pool, one `gh run list`
  each, and picks the least loaded (home on a tie). For a pool it dispatches `<kit>.yml` with
  `sha=<HEAD>`, finds the run by its name, records it in the kit's `.git/kit-ci-run.json`, then
  cancels the kit's own run of the push and the previous pool run, so HEAD is tested once.
  `wait`, `status` and `failures` read the recorded run while it is of HEAD (else the kit's own
  runs), and each says which repository's run it reads. `land` lands a pool run only when it
  passed, is named `<kit> <HEAD>` and its artifact `tested` says `KitionAI/kition-<kit>` at HEAD.
  `push --full` sends even a text-only change to the least loaded place.
  `KIT_CI_POOL=<org>/<repo>` sends the run to that pool whatever the load (to try a new one), and
  `KIT_CI_POOLS=<file>` reads another list, and `KIT_CI_POOLS=none` runs everything at home (as
  an empty list does), for when a pool misbehaves. What stays in each kit's own
  `ci.yml`: the nightly run on `main`, pull requests, the text-only path, and any push run the
  driver does not cancel. `KitionAI/kit-runner` is a test pool inside KitionAI (it adds no jobs;
  it proves the mechanics) and the template for new pools.
- **Adding a pool** (a maintainer):
  1. Create the organization (GitHub Free) and in it a public repository, for example
     `gh repo create <org>/kit-runner --public --description "CI runners for the public Kition kits (no source lives here)"`.
  2. `node scripts/kit-ci-runner-repo.mjs <dir>`, then in `<dir>`: `git init -b main`,
     `git add -A`, commit, `git push git@github.com:<org>/kit-runner.git main`.
  3. In the repository's Settings, Actions, General: Actions enabled and "Allow all actions and
     reusable workflows" (or
     `gh api -X PUT repos/<org>/kit-runner/actions/permissions -F enabled=true -f allowed_actions=all`).
  4. Add `{ "repo": "<org>/kit-runner" }` to `pools` in `scripts/kit-ci-pools.json` and land it.
     Nothing else: no secret, no token, no change in the kit repositories. To try the pool first:
     `KIT_CI_POOL=<org>/kit-runner scripts/kit-ci.sh push <kit>`.
  A pool runs `kit-ci.yml` and the kit-checkout action at `main` here, so a broken push to Kition's
  `main` breaks every pool's runs as it breaks every kit's.
- **Before pushing a change to the kit CI files** (`.github/workflows/kit-ci.yml`,
  `.github/actions/`, `scripts/kit-ci*`): every kit and every pool reads them from `main` the
  moment the push lands, and nothing tries them first: an invalid `action.yml` fails every
  kit's build, Rust and test jobs at once ("Failed to load .../kit-checkout/action.yml"), and
  actionlint does not catch it, as it lints workflows, not action metadata. So run `node scripts/check-workflows.mjs`
  (part of `pnpm lint`, hence of CI's verify job) and `actionlint` (CI's
  repository-guards job runs 1.7.12) before the push. The check parses every
  `.github/workflows/*.yml` and `.github/actions/**/action.yml` strictly (no duplicate keys, no
  tabs, no syntax errors, with the line); requires a composite action's `name`, `description`,
  `runs.using: composite`, `shell` on every `run` step and a string `description` on every input;
  and checks that every `inputs.X` an expression reads is declared, that every use of one of
  this repository's actions or reusable workflows names one that exists and passes every
  required input and no undeclared one, and the same for the callers of `kit-ci.yml` written
  here (`scripts/kit-ci-install.mjs` for the kits, `scripts/kit-ci-runner-repo.mjs` for the
  pools). `--caller <file>` adds a caller from another checkout, for example
  `--caller ../kition-html/.github/workflows/ci.yml`. After the push, watch the next kit run that
  starts (`gh run list -R KitionAI/kition-<kit>` or a pool's `kit-runner`) get past its checkout
  steps.

## 5. Adding A Kit: Checklist

Kit repository:

1. Create the standalone repository (a clone, never a GitHub fork). A kit
   based on another project credits it only in the kit's `NOTICE`.
2. Add the SDK crate `kition-<kit>-kit` in `bindings/wasm` on kition-base's `kition-kit`
   (section 3), with
   `check_contract` in its tests plus the kit's own tests.
2b. Under engine contract 2, add kition-base's `kition-convergence` as a
   dev-dependency of the SDK crate and a `tests/convergence.rs` adapter
   (`KitAdapter`) that drives the document through its commands; it must
   report `level6()`, write its report with `save_if_requested()`, pass its
   WebAssembly parity check with `KITION_WASM_ENGINE` set, and meet the
   collaboration budgets in section 7 (`tests/perf.rs`). `node
   tools/check-manifest.mjs kit.json --convergence <report.json>` then
   reports L6.
2c. Implement `KitDocument::check` (kition-base `docs/platform/sets/agent.md`, A21–A23): diagnostics with
   stable `<kit>.<name>` codes, a `target`, and a `fix` command hint where
   one exists, errors first, each code covered by a synthetic test. Agents
   reach it as `<prefix>_check`, embeds as `editor.check()` (Slide's
   and Sheet's `bindings/wasm/src/check.rs` are the examples).
3. Add the headless executable `kition-<kit>` in `bindings/headless`:
   `kition_headless::run_manifest::<KitDocument>(include_str!("../../../kit.json"), SANDBOXED, VOLATILE)`.
   Add `"headless": { "executable": "kition-<kit>", "protocol": "kition-kit/1" }`
   to `kit.json`. `SANDBOXED` lists commands whose file parameters the
   engine reads through lent files (otherwise commands naming files are
   refused for the agent); `VOLATILE` lists `inspect()` keys that are session
   state, so `view.describe` survives a save. Pass the conformance suite:
   `cargo run -p kition-kit-conformance -- --kit <kition-<kit>> --manifest kit.json
   --fixture <file> --edit-command <id> --edit-params '<json>'`, 13/13.

Kition runtime and desktop:

4. Nothing to register for the agent: the runtime finds the kit from its
   `kit.json` (package, `--kits-dir`, or beside its headless executable).
5. Nothing to map: a file only a kit knows has the kit's name as its format,
   and both the desktop shell (`src-tauri/src/workspace/formats.rs`) and the
   renderer (`src/services/workspaceFormats.ts`) read the kit's extensions
   from its `kit.json` (`formats`: `edit` first, then `view`). Only a kind of
   file Kition shows itself (an image, a text file) is in their own tables.
6. Say in `kit.json` how its agent tools read (K21): `agent.describe` (`noun`,
   `fileTypes`, `reports`, `covers`, `queries`, `example`). A kit whose engine
   renders previews itself (KHP A39: `{slide?, target?, scale?, maxSize?}`
   answers `{png}`) names that command in `agent.render`; a kit that exports
   for the agent (KHP A41) names the command and the answer field holding the
   base64 file in `agent.export` (`command`, `data`, and fixed `params` so the
   open editor and the headless kit export the same thing, A26), for every
   extension in `exports`. The draft tools follow `agent.drafts`, query and
   batch `agent.objectModel` (A35). The renderer's prompt for an open or
   mentioned kit file reads `agent.prefix` and `agent.describe.noun` from the
   catalog (`src/features/agent/lib/documentMentions.ts`). Add the kit's
   manifest to kition-base `crates/kition-kits/tests/fixtures/kits/` (the
   renderer's unit tests install those as their catalog), and a case to its
   `tests/sdk_kits.rs` with a small fixture.
7. Keep `contracts/runtime/kits.schema.json` in step with any new route or
   detail shape, and regenerate the renderer types.

Kition renderer:

8. An entry in `kits/modules.json` (the contract check) and the kit in
   `KIT_UIS` in the `Makefile`. Then `make kit-ui-<kit>` and
   `pnpm check:kit-modules`, and when it is ready to ship, the kit's
   Package workflow and `node scripts/pin-kits.mjs <kit>` (section 4b).
9. Nothing to register in the renderer's code: the kit is in the workspace
   when it is pinned in `kits/kits.lock.json` and its package is in the
   build. Its `kit.json` says what it opens (`formats`), what it creates
   (`creates`: id, extension, base name, size) and its engine. For a create
   menu item, add the kit's name to its group in `kits/menu.json` and
   `createMenu.format.<creates id>` to the six locales; its icons are
   `public/kit-icons/<name>.svg` and `<name>-small.svg`. A format the file
   preview already shows (PDF, Office) keeps `document_read` for its text in
   the linked-file prompt (`TEXT_EXTRACTED` in
   `crates/kition-kits/src/tools.rs`).
10. An e2e spec like `e2e/photo-embedded.spec.ts` on
    `e2e/helpers/embeddedKit.ts`. It makes a real fixture with the package's
    engine in Node and covers open, edit, and save in the kit's editor; it
    skips itself when the package is not built. Add it to `KIT_E2E` in the
    `Makefile`.

`make kit-dev` builds every kit package and kit executable and points the
runtime at the executables (`KITION_KIT_<KIT>_BINARY`). `make kit-dev-cache`
does the same but builds only what changed (`scripts/kit-dev-build.mjs`). It
rebuilds a kit's package or executable when the kit's files differ from its
last build, committed or not: committing what was built rebuilds nothing. A
package is also rebuilt when the `kition-base` or `kition-tessera` checkout
changed (kition-base's tools check the package, and with `KITION_LINK=1` its
editor links both), and either part is rebuilt when its output is gone or
was replaced (`make kit-fetch`). Ignored files and tool caches (`.vite/`,
`__pycache__/`) do not count. Each build is recorded in
`target/kit-dev-cache.json`: the kit's commit, whether it had uncommitted
changes, and the paths of its package and executable. One build runs at a
time: while one runs, a second `make kit-dev` or `make kit-dev-cache` refuses
to start (`target/kit-dev-build.lock`).

Before finishing, run `pnpm -s typecheck && pnpm -s lint`; the full checks
and tests, the kit's e2e among them, run in CI. Then try the kit in the real
desktop app (`pnpm dev`) with a large file.

## 6. Rules Learned The Hard Way

These rules apply to the kits' own editors (`@kition/base/editor`'s canvas and engine
worker).

Loading and security:

- The CSP in `index.html` allows `'wasm-unsafe-eval'` in `script-src`. That
  permits compiling WebAssembly only; JavaScript `eval` stays blocked. Never
  widen it further.
- Import an SDK by **absolute URL**
  (`new URL('/kits/…', location.href).href`). Vite's dev server rewrites
  root-relative dynamic imports with `?import` and refuses files in
  `public/` (HTTP 500).
- In-page saves go through `PUT /v1/kits/files?path=` with the raw bytes
  (`application/octet-stream`, up to 2 GiB). It accepts only extensions a kit
  handles, only inside the workspace, and replaces the file atomically. Do
  not send files as base64 JSON; axum's default 2 MB limit and the size
  overhead make large files fail.

Responsiveness:

- The engine never runs on the page's thread: one worker per open document.
  With this, a 4096 × 4096 PSD opens (about 0.9 s) and saves (about 1.9 s)
  with zero main-thread long tasks; on the page thread it froze the UI for
  the same time.
- Pan and zoom redraw the cached frame immediately; a fresh render follows
  120 ms after the view settles. Only one full render runs at a time; a
  request meanwhile renders again afterwards.
- Below 1:1 render at a whole-number reduction 1/k (k = floor(1/scale), so
  never blurrier than the screen) via `renderArea`. Then a stroke's patch
  (`renderArea` of the touched area at the frame's k) matches a full render
  exactly. Fractional reductions produced visible one-pixel seams.
- After an edit, repaint only the damaged area. Pass it to `run(…, damage)`.
  For a brush it is the points' bounds plus half the size and a 2 px soft
  edge. A patch computed for a frame that has since been replaced triggers a
  full render instead. Measured on 4K: 23 ms instead of 226 ms at fit.
- Keep the stroke preview on an overlay canvas until the engine's patch
  lands, so nothing flickers.

Saving and the agent:

- `save()` returns bytes; call `markSaved()` only after the write succeeded,
  and only if `revision` did not move during the write.
- While the tab is in front, `useKitDocument` checks the file's
  `etag`/`last-modified` every 2 s. A clean document reloads in place and
  keeps the view. A dirty one shows the changed-on-disk notice (keep mine,
  or load the new version), never a silent overwrite. After its own save it
  records the new stamp, so it does not reload itself.
- "Ask agent" saves first, because the agent works on the file on disk.

React and the canvas:

- `KitCanvas` focuses the editor itself on pointer down and suppresses the
  browser's mousedown focus. Otherwise a field a tool opens (Type) loses focus
  the moment it appears.
- Selection-only commands repaint nothing: pass an empty damage area
  (`NO_REPAINT` in Photo), then trace the selection with an SDK extra.
- Engines refuse edits that make no sense for the target (painting a type
  layer). Show the engine's message in the notice; in tests, pick a valid
  target first instead of expecting success everywhere.

- Remember the last view (for reloads) only after the canvas placed it by
  fitting or by restoring. StrictMode's double effects otherwise store the
  default view and the image opens at 100% in the corner.
- Wheel listeners must be registered with `{ passive: false }` to prevent
  page scrolling. Use pointer capture and coalesced events for strokes.

Exports (Film's MP4):

- A kit that turns its document into another file (a movie from a video
  project) declares the extension in `KitDefinition.exports`. `PUT
  /v1/kits/files` writes an export only as a new file, never over an existing
  one, so an original clip cannot be overwritten. The editor picks an unused
  name (`bars 2.mp4`).
- Long exports run in steps inside the worker (`file.exportMedia` without
  `wait`, then the `exportStep(job, ms)` extra until finished, `takeFile` for
  the bytes), with progress and a stop button; the page never blocks. 1080p
  H.264 encodes at about 5 times slower than real time in single-threaded
  WebAssembly.
- Editing a file the kit does not own (an mp4) goes through a project: "Edit
  in Film" on the video viewer makes `<clip>.kfilm` beside the clip
  (`createKitFile` with a `prepare` step that imports it and builds a
  sequence from it) and opens it. The clip itself is never changed.

Time-based kits (Film):

- Sound leads, the picture follows. The engine mixes audio through an SDK extra
  (`audio(start, frames)`); `FilmAudioPlayer` schedules half-second chunks
  about a second ahead on a WebAudio context, and playback sets the playhead
  from that context's clock. A chunk that arrives late plays its remaining
  part, so sound never drifts. Without a running context (no device, autoplay
  refused) the clock falls back to wall time.
- Create the AudioContext inside the play gesture and call `resume()` there:
  WebKit (the desktop app's WKWebView) starts a new context suspended, while
  Chromium starts it running. Start the playback clock synchronously in the
  gesture, never after an `await`; a clock whose origin is set later reads
  "seconds since page load" and playback stops on its first frame (this
  shipped once and only failed in the desktop app).
- Test in WebKit too: `make kit-e2e-webkit` runs the in-page kit specs in
  Playwright's WebKit. Mocks must behave like the runtime: its file server
  sends `Last-Modified` (readable across origins), not an `ETag`, and
  Playwright cannot read Blob request bodies in WebKit
  (`e2e/helpers/requestBody.ts`).
- Space belongs to play and pause in a player (`spacePans={false}`).

Learned from Film (the second kit):

- Never debounce anything that must eventually happen. Playback changes the
  document every frame, and a debounced command refresh never fired, so no
  shortcut matched. Throttle instead.
- Ask the engine at key-press time whether a command can run; cached enabled
  states lag a fast select-then-delete.
- When two commands bind Delete and Backspace, the exact key wins; `Delete`
  also answering to Backspace (the Mac key) is only a fallback.
- Multi-step edits are normal (create, then place). The contract checkers take
  a list of steps, where `"$0.item"` is step 0's result field.
- A second kit finds what the first hides: `export_kit_document!`, and later
  a kit's extras, only built because Photo happened to depend on wasm-bindgen.
  Test SDK changes on a kit that does not: kition-base's CI builds
  `examples/grid-kit` (with an extra) with wasm-pack and runs the JavaScript
  checker on it.

Product:

- Kition draws all chrome; kits contribute commands (with menu paths and
  shortcuts), tools, and panels. Follow `docs/design.md`: purple primary
  `#5645d4`, 8 px buttons, 12 px cards, light surfaces, no scroll bars inside
  the canvas region.
- Status-bar timings (open, render, stroke) are part of the editor; keep them
  so performance can be checked in the real app.

Engine tools:

- The selection (outlines, anchors, the bounding box, the hover highlight)
  is drawn by the kit's SDK crate and returned as engine overlays. Never redraw it in the
  host: every host would have to, and it would drift from the engine.
- Overlays are a `decorate` function, not the preview canvas, so they stay in
  place across pans, zooms, and repaints. Assert one in e2e by its pixel
  colour (the layer colour of a square's centre point).
- A resolution-independent engine renders sharp above 1:1: the viewport
  already asks `render` for `zoom × devicePixelRatio`, so the SDK draws at
  that scale instead of enlarging a 1:1 frame.
- Keys pressed while the engine is still answering a click are decided when
  the click is answered: the click may have started a text frame. Deciding at
  once with the last answer sent a fast typist's first letters to tool
  shortcuts (type right after the drag that makes a frame to test it).
- An engine whose document holds pages lays them out on one canvas;
  the document pixels are that canvas, so the host's viewport, overlays, and
  damage work unchanged. Open on the first spread with `initialArea`, not the
  whole canvas shrunk to fit.
- Build with an absolute `CARGO_TARGET_DIR`: `wasm-pack` runs cargo inside
  the crate's folder, so a relative one lands in a stray directory there.

Command-line kits (CAD):

- An engine driven by prompts (pick a point, type a distance) maps onto engine
  tools directly: a tool is the command of the same name, clicks answer its
  prompts, and the prompt is a `status` request. When a command starts or ends
  other than by the host's choice (the command line, a menu, Enter), the
  engine sends `switchTool` so the rail follows, and treats a `selectTool` for
  the command already running as a no-op, or following the switch cancels it.
- Expose the command line as an ordinary command (`commandLine` with
  `{text}`), so the host's bar and agents use the same path, and refuse
  through it every command whose parameters name a file, as `kition-headless`
  does; otherwise the command line is a way around the agent's file rules.
- Below 1:1 the viewport shows exact reductions of the 1:1 pixels, so one-pixel
  hairlines fade to light grey at a fitted zoom. Draw them two document pixels
  wide at 1:1, thinning to one screen pixel as the view zooms in.
- Report `busy` while objects are selected, so Escape (clear) and Delete
  (erase) reach the engine.
- Choose document pixels from the drawing alone (CAD: a power-of-two scale of
  limits and extents), so a saved drawing reopens to the same pixels.

Slide and page kits (Slide):

- Stack the slides on one canvas in document pixels (points), so the host
  scrolls the slides; a press on another slide makes it current before the tool
  sees it, and the gesture keeps that slide until it ends. Give the spec an
  `initialArea` (the first slide) and a `focusArea` (the current slide), which
  the editor brings into view only when it is mostly offscreen, so a click
  never moves the view.
- Paint an opaque pasteboard around the slides; transparent gaps show the
  canvas checkerboard.
- Cache 1:1 slide images by the slide's `Arc` and its masters, so zoomed-out
  views (exact reductions of 1:1) do not render every slide again.
- An engine that types into the one selected shape reports
  `wantsText` while one shape is selected; otherwise the host keeps the keys.
- Engines built with kition-resources need the checkout next to the kit
  repository (`../kition-resources`), or web builds have no fonts and text is
  invisible. The faces an editor hands to `addFont` come from
  `../kition-resources` (`KITION_RESOURCES_DIR`), Kition's own font repository.
- Kit editors install the published `@kition/base` and `@kition/tessera`
  packages from npm, pinned by the kit's
  `web/pnpm-lock.yaml`; `pnpm install --frozen-lockfile` works whether or not
  other checkouts sit beside the kit. With `KITION_LINK=1`, the kit's
  `web/.pnpmfile.cjs` links kition-base and kition-tessera checkouts instead
  (`KITION_BASE`, `KITION_TESSERA`; default `../kition-base` and
  `../kition-tessera`) and rewrites the lockfile, which is not committed;
  `scripts/build-kit-ui.sh` honours it and `scripts/package-kit.sh` never uses it.
  Each kit's Vite config allows reading those checkouts. Kits draw icons
  from `@kition/tessera/icons/react` or `@kition/base/editor`'s `TesseraIcons`, never
  from lucide-react, and name icons for their own engine commands in
  `web/src/commandIcons.ts` (`registerCommandIcons`).

Text kits (Doc):

- A word processor always types: report `busy` and `wantsText` all the time,
  so every printable key and editing key reaches the engine, and command
  shortcuts (`Cmd+B`) reach the frame. Turn the engine's `Mod+` shortcuts into
  `Cmd+`.
- Keep the session in a `RefCell` when laying out needs `&mut` (the Doc kit
  caches its layout), since `render` and `inspect` take `&self`. Never mark
  the document changed for a caret or selection move.
- An engine that fills its whole output with paper (`render_region`) renders
  each page's visible piece separately and copies it into place.

Grid kits (Sheet):

- The SDK crate paints the grid itself (cell fills, borders, text, alignment,
  number formats), and the kit repository's gap list (the Sheet kit's
  `docs/gaps.md`) names what is not drawn yet.
- Typing goes to the active cell and is entered on Enter, Tab, or an arrow;
  until then it is an overlay, so the document is not changed (and
  not dirty) by keys alone.
- Give a canvas much larger than a window an `initialArea` near 1:1 (the
  top-left cells), not the whole canvas shrunk to fit.

Tool-table kits (PDF):

- An engine whose agent surface is a JSON tool table (the PDF kit's
  `automation`) can be the kit's command list: fill in the document argument,
  convert each JSON Schema to the standard's parameter schema (and check it
  with `kition_kit::schema::validate`), and map undo and redo to `edit.undo`
  and `edit.redo`. Leave out tools that open, save, combine, or split other
  files, that make new documents (`out`), reach printers, keychains, or trust
  stores, or run any registry command; drop file parameters from schemas and
  refuse them in `execute`.
- An incremental save must be rebased on the exact bytes the host wrote: keep
  them from `save` for `mark_saved`.

Time-based kits (Motion):

- An export through the engine's own queue (a Render Queue item) changes the
  project and marks it unsaved. Render from a scratch session holding a copy
  of the project instead (Motion's `renderMovie`), so exporting never dirties
  the document.
- Resolve an engine's relative output paths against a virtual root in the
  SDK. Engine defaults such as the home folder or `~/Movies` are host paths and
  must never appear in a kit's memory keys or reports.
- A command that only moves the current time (`time.set`) must not bump the
  revision; then playback never marks the file unsaved. Cache the rendered
  frame per revision and time, since `render` and `renderArea` both ask.

## 7. Performance Budget

Measured for Photo in Chromium on a 4096 × 4096 PSD with four layers, in a
1280 × 720 window. Confirm new kits against the same budget, and check the
desktop app's status bar too.

| Step | Budget | Photo |
| --- | --- | --- |
| Open (worker) | < 1.5 s, no long tasks | 0.8 to 0.9 s, none |
| Full render at fit | < 300 ms, off the page thread | 220 ms |
| Repaint after a stroke | < 50 ms | 11 to 23 ms |
| Pan and zoom | next frame | immediate (cached frame) |
| Save | < 3 s, no long tasks | 1.3 to 1.9 s, none |

Film, measured on the built SDK in Node with real H.264 through lent files
(single-threaded WebAssembly): 1080p next frame 25 to 34 ms, a seek 200 to
400 ms (decoding from the keyframe), the same frame again 26 ms, and 3.7 MB
read of an 8 MB clip for five frames. Playback skips frames the engine cannot
keep up with; the status bar shows the frame rate reached.

### Collaboration budgets (engine contract 2, L6)

Every contract 2 kit also has budgets for shared editing, measured by the
convergence suite's perf mode (kition-base `kition-convergence`, `perf`) on
the kit's own working document: a document built from 200 random commands,
or the adapter's `large()` fixture. Run it from the kit repository with
`cargo test --release -p <kit>-sdk --test perf -- --ignored --nocapture`
(native, Apple M-series, release build, other builds running alongside).

| Step | Budget |
| --- | --- |
| Open a KDM state from a snapshot | < 50 ms |
| Apply 1,000 remote changes, each its own import | < 10 s (10 ms a change) |
| Local keystroke to paint (the command and the repaint of the visible page) | p95 < 50 ms |
| Memory per KDM state of the working document | < 16 MB |

| Kit | Objects, snapshot | Open | 1,000 remote changes | Keystroke p50 / p95 | Memory per KDM state |
| --- | --- | --- | --- | --- | --- |
| Doc | 173, 59 KB | 2.3 ms | 11.8 s (7 ms a change when idle) | 9.0 / 25 ms | 2.2 MB |
| Slide | 354, 167 KB | 6.0 ms | 2.5 s (an import re-reads only the slides it touched) | 4.8 / 6.0 ms (one slide shown, as in the editor) | 4.1 MB |
| Sheet | 369, 141 KB | 2.4 ms | 3.5 s | 5.7 / 6.0 ms | 1.5 MB |
| Mockup | 285, 160 KB | 9.2 ms | 2.4 s | 4.4 / 6.0 ms (a 1440 × 900 view) | 3.4 MB |

Doc is over the remote-change budget only while other builds load the
machine. A kit over
budget records it here until it is fixed.

## 8. The Kition Base Repository

`KitionPkg/kition-base` (Apache-2.0) is what every kit is built on:

- `crates/kition-kit`: the contract trait, export macro, contract checker,
  lent files, and raster helpers;
- `examples/grid-kit`: the smallest complete kit;
- `tools/check-sdk.mjs`: the built-SDK checker (Kition's
  `scripts/check-kit-module.mjs` is the same checker with the `kits/modules.json`
  registry);
- the contract (kition-base `docs/platform/reference/contract.md`); CI builds the example for wasm32.

Kits pin it by commit (`kition-kit = { git = "https://github.com/KitionPkg/kition-base", rev = … }`)
with `net.git-fetch-with-cli = true`. Every kit uses it. The host
side, the part that loads an engine in a page, is `@kition/base/editor/engine`; Kition keeps
no copy of it.

Rules:

- Contract changes happen in kition-base, bump `CONTRACT_VERSION` there and
  `KIT_CONTRACT_VERSION` in its `packages/kit-editor/src/engine/kitModule.ts` together, and
  update both checkers.
- Anything a second kit would need goes into kition-base, not into one kit.
- Kit-specific behavior never leaks into the core. Use `invoke` for extras,
  `describe` for view models, and `KitTool` for interaction.
