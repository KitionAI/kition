<div align="center">

<a href="https://kition.ai"><img src="docs/readme/kition-logo.png" alt="Kition logo" width="64" /></a>

# Kition

</div>

<p align="center">
  <strong>Kition: the open pro suite for AI.</strong><br />
  Notes, tables, boards and professional editors in one desktop workspace, edited by you and your agent.
</p>

<p align="center">
  <a href="https://github.com/KitionAI/kition/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/KitionAI/kition/ci.yml?branch=main&amp;style=flat-square&amp;logo=githubactions&amp;logoColor=white&amp;label=CI" alt="CI status" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/KitionAI/kition?style=flat-square&amp;color=5645d4" alt="License: Apache-2.0" /></a>
  <img src="https://img.shields.io/badge/version-0.1.1-5645d4?style=flat-square" alt="Version 0.1.1" />
  <img src="https://img.shields.io/badge/status-beta-f5d75e?style=flat-square" alt="Project status: beta" />
  <img src="https://img.shields.io/badge/macOS-supported-5645d4?style=flat-square&amp;logo=apple&amp;logoColor=white" alt="macOS supported" />
  <img src="https://img.shields.io/badge/Windows-supported-5645d4?style=flat-square&amp;logo=windows11&amp;logoColor=white" alt="Windows supported" />
  <img src="https://img.shields.io/badge/Linux-experimental-f5d75e?style=flat-square&amp;logo=linux&amp;logoColor=111827" alt="Linux experimental" />
</p>

<p align="center">
  <a href="https://kition.ai">Website</a> ·
  <a href="https://developer.kition.ai">Developers</a> ·
  <a href="https://discord.gg/bFSjRDjVY">Discord</a> ·
  <a href="https://www.reddit.com/r/Kition">Reddit</a> ·
  <a href="https://x.com/KitionAI">X</a> ·
  <a href=".github/CONTRIBUTING.md">Contributing</a> ·
  <a href=".github/SECURITY.md">Security</a>
</p>

<p align="center">
  <a href="https://github.com/KitionAI/kition-showcase"><img src="docs/readme/kits-grid.webp" alt="Sixteen files made with Kition's kits, one per kit: a release plan note, a task tracker table, a mind map board, a magazine feature document, a sign-up forecast spreadsheet with a chart, a dashboard slide, an annotated PDF report, a coffee shop landing page, a sale poster, a mountain lake illustration, a garden trifold, an analytics dashboard design, an aurora title card, a logo reveal, a lighting circuit drawing and a 3D donut." width="100%" /></a>
</p>

<p align="center"><sub>Sixteen files, one per kit, each made with the kit's own commands and drawn by its own engine. More in <a href="https://github.com/KitionAI/kition-showcase">Kition Showcase</a>.</sub></p>

Kition is a desktop workspace where every file opens in a real editor, and an AI agent works on
the same files with the same commands you use. A video timeline, a motion graphic, a layered
image, a slide deck, a spreadsheet, a Word document, a PDF, a note or a whiteboard: each is an
ordinary file in your workspace folder, opened by a **kit**, the editor for that kind of file.

The agent does not paste text back at you. It reads the file through the kit, changes it with the
kit's commands, previews the result, and runs the kit's checks. You see every change, and you can
let it work in a draft that you review before anything changes.

> Kition is in beta. Keep backups of important workspaces.

## What you can do

- **Open sixteen kinds of files.** Videos, motion graphics, photos, vector art, page layouts,
  interface designs, documents, spreadsheets, slides, PDFs, web pages, notes, tables, boards, CAD
  drawings and 3D scenes. See [Kits](#kits).
- **Hand work to the agent.** It edits the open file through the kit's object model, exports it to
  another file, and previews a page, a frame or a region with the kit's own renderer.
- **Review before you keep.** The agent can work in a draft; a write that rests on something you
  have changed since is refused instead of written over your work.
- **Start from working examples.** The Getting Started workspace has tables whose AI fields and
  scenarios extract, generate and summarize from each row.
- **Script your workspace.** A workspace script edits the open document through the kit's object
  model.

## Kits

A kit is the editor for one kind of file. Its engine is written in Rust, compiled to WebAssembly
and run in a Web Worker; the kit draws its own editor inside Kition. The agent drives the same
engine through the kit's tools, over the [Kit Harness Protocol](https://github.com/kitharness/kitharness).
Every kit is open source in its own repository, and the packages Kition ships are pinned in
[`kits/kits.lock.json`](kits/kits.lock.json).


| Product line | Kit | Edits | Opens | Creates |
| --- | --- | --- | --- | --- |
| Media | [Film](https://github.com/KitionAI/kition-film) | Video timelines | `.kfilm` | `.kfilm` |
| Media | [Motion](https://github.com/KitionAI/kition-motion) | Motion graphics with keyframes and effects | `.kmotion` | `.kmotion` |
| Office | [Note](https://github.com/KitionAI/kition-note) | Markdown notes, saved byte for byte | `.md` `.markdown` | `.md` |
| Office | [Table](https://github.com/KitionAI/kition-table) | Tables, views and dashboards in one file | `.ktable` | `.ktable` |
| Office | [Board](https://github.com/KitionAI/kition-board) | An infinite whiteboard for diagrams, mind maps and sketches | `.kboard` | `.kboard` |
| Office | [Doc](https://github.com/KitionAI/kition-doc) | Word-processing documents | `.docx` `.html` `.htm` | `.docx` |
| Office | [Sheet](https://github.com/KitionAI/kition-sheet) | Spreadsheets with formulas | `.xlsx` `.xlsm` `.xltx` `.xltm` `.xls` `.xlt` `.et` `.ett` `.xlsb` `.ods` `.csv` | `.xlsx` |
| Office | [Slide](https://github.com/KitionAI/kition-slide) | Slides, including `.pptx` files | `.kslide` `.pptx` | `.pptx` `.kslide` |
| Office | [PDF](https://github.com/KitionAI/kition-pdf) | Read and edit PDF files | `.pdf` | `.pdf` |
| Office | [HTML](https://github.com/KitionAI/kition-html) (Preview) | HTML pages, with a live preview | `.html` `.htm` | `.html` |
| Design | [Photo](https://github.com/KitionAI/kition-photo) | Layered images, including `.psd` files | `.psd` `.psb` `.kphoto` | `.psd` |
| Design | [Vector](https://github.com/KitionAI/kition-vector) | Vector graphics | `.kvector` `.svg` `.ai` `.eps` | `.kvector` |
| Design | [Layout](https://github.com/KitionAI/kition-layout) | Page layouts: flyers, posters and books | `.klayout` `.idml` | `.klayout` |
| Design | [Design](https://github.com/KitionAI/kition-design) (Preview) | Interface and screen designs | `.kdesign` `.fig` `.sketch` | `.kdesign` |
| Engineering | [CAD](https://github.com/KitionAI/kition-cad) | 2D CAD drawings | `.dxf` | `.dxf` |
| Engineering | [Scene](https://github.com/KitionAI/kition-scene) (Preview) | 3D scenes | `.kscene` | `.kscene` |

Kits marked Preview are early: expect gaps. To embed a kit in your own app or give it to your own
agent, see the [Kition SDK](https://github.com/KitionAI/kition-sdk) and
[developer.kition.ai](https://developer.kition.ai).

### Give the kits to your agent

Claude Code, Codex, Cursor and any other MCP client can use the kits without the app, through
`kition`, the SDK's command line. Nothing is compiled:

```sh
npm install -g @kition/cli        # Node.js 20 or later; gives the kition command
kition agent add claude           # or codex, cursor: registers kition's MCP server
```

Each kit downloads the first time the agent opens one of its files; `kition kit install <kit>`
installs one ahead of time. Without installing:
`claude mcp add kition -- npx -y @kition/cli mcp --workspace "$PWD"`. Without Node.js:
`curl -fsSL https://unpkg.com/@kition/cli/dist/install.sh | sh`, which installs `kition` from npm
(registry.npmjs.org, else registry.npmmirror.com)
(Windows: `irm https://unpkg.com/@kition/cli/dist/install.ps1 | iex`).
More in the SDK's [`kition` guide](https://github.com/KitionAI/kition-sdk/blob/main/docs/sdk/cli.md).

## Install

Desktop builds of Kition for macOS, Windows and Linux will be published on
[GitHub Releases](https://github.com/KitionAI/kition/releases). Until then, Kition runs from
source: see [CONTRIBUTING.md](.github/CONTRIBUTING.md#run-from-source).

## What is in this repository

Everything that makes up the Kition desktop app:

- the React renderer (`src/`): the workspace, the kit host, the agent, settings and scenarios;
- the Tauri desktop shell (`src-tauri/`);
- the Rust runtime (`crates/`), which the shell runs in-process and which serves its HTTP API on
  loopback only ([runtime development](docs/runtime-development.md));
- the runtime contracts (`contracts/runtime/`), mocks, fixtures and tests;
- the kit pins (`kits/`) and the packaging and release workflows.

## Privacy

Kition Desktop collects and sends no usage analytics: it records no product events, and there is no
setting that turns them on.

## Contributing

Issues and pull requests are welcome. How to run Kition from source, the repository layout, the
technology it uses and the rules every change follows are in
[CONTRIBUTING.md](.github/CONTRIBUTING.md). Report security issues through
[SECURITY.md](.github/SECURITY.md), not a public issue.

## Sponsors

Kition is made by one developer; sponsoring helps keep it going.
[Sponsor Kition on GitHub](https://github.com/sponsors/KitionAI) with any amount, once or monthly.
There are no ads in Kition's software: not in the desktop app, the kits or the Kition SDK.

<!-- kition-family:begin (generated by kition-sdk from templates/community/repositories.json, its family; edit the data there, not this text) -->
## The Kition family

Kition is the open pro suite for AI: 16 kits, editors that people and AI agents use on the same files, and the products around them ([all repositories](https://github.com/KitionAI)).

| Product | What it is | Links |
| --- | --- | --- |
| **Kition Desktop** | The open pro suite for AI: 16 editors and an agent in one desktop app | [GitHub](https://github.com/KitionAI/kition) · [kition.ai](https://kition.ai) |
| Kition SDK | Put Kition's editors in your product, and give the same files to your AI agent | [GitHub](https://github.com/KitionAI/kition-sdk) · [developer.kition.ai](https://developer.kition.ai) |
| `kition` command line | Install kits on demand and run them for your agent: `npx @kition/cli` | [developer.kition.ai](https://developer.kition.ai) · [Guide](https://github.com/KitionAI/kition-sdk/blob/main/docs/sdk/cli.md) |
| Kition One | A self-hosted team workspace built on Kition's kits | [one.kition.ai](https://one.kition.ai) |
| Kition Server | Real-time co-editing for kits, self-hosted | [developer.kition.ai](https://developer.kition.ai) |
| Kit Harness Protocol (KHP) | The open protocol between a kit and its host | [GitHub](https://github.com/kitharness/kitharness) · [kitharness.org](https://kitharness.org) |
| Kition Tessera | The design system for kits | [GitHub](https://github.com/KitionAI/kition-tessera) · [tessera.kition.ai](https://tessera.kition.ai) |
| Kition Showcase | Sample files for every kit | [GitHub](https://github.com/KitionAI/kition-showcase) |
| Kition Universe | A 3D map of the kits and what they make | [GitHub](https://github.com/KitionAI/kition-universe) · [universe.kition.ai](https://universe.kition.ai) |
| Kition Fonts | The open fonts the editors use | [GitHub](https://github.com/KitionAI/kition-fonts) |

| Product line | Kits |
| --- | --- |
| Office | [Note](https://github.com/KitionAI/kition-note) · [Table](https://github.com/KitionAI/kition-table) · [Board](https://github.com/KitionAI/kition-board) · [Doc](https://github.com/KitionAI/kition-doc) · [Sheet](https://github.com/KitionAI/kition-sheet) · [Slide](https://github.com/KitionAI/kition-slide) · [PDF](https://github.com/KitionAI/kition-pdf) · [HTML](https://github.com/KitionAI/kition-html) (Preview) |
| Design | [Photo](https://github.com/KitionAI/kition-photo) · [Vector](https://github.com/KitionAI/kition-vector) · [Layout](https://github.com/KitionAI/kition-layout) · [Design](https://github.com/KitionAI/kition-design) (Preview) |
| Media | [Film](https://github.com/KitionAI/kition-film) · [Motion](https://github.com/KitionAI/kition-motion) |
| Engineering | [CAD](https://github.com/KitionAI/kition-cad) · [Scene](https://github.com/KitionAI/kition-scene) (Preview) |
<!-- kition-family:end -->

## License

Apache-2.0 ([LICENSE](LICENSE)).
