# Contributing to Kition

Thank you for contributing to Kition.

## Principles

1. **Solve one user problem at a time.** Keep a change focused on a single feature, fix,
   refactor, or documentation outcome.
2. **Preserve local ownership.** Workspace files, credentials, and runtime boundaries are
   product contracts, not implementation details to work around.
3. **Make claims from real state.** UI copy, documentation, and tests must not imply that Kition
   completed, verified, protected, or observed something unless the code has the result data to
   support that claim.
4. **Test user-visible behavior.** Use unit tests for pure logic and component behavior, and
   end-to-end tests when the behavior depends on routing, the desktop shell, browser events,
   persistence, or a real rendered interaction.

## Required Reading

Read the files that own the affected surface before editing:

- [`docs/quality.md`](../docs/quality.md) for tests, cases, and expected results.
- [`docs/product-ui-style.md`](../docs/product-ui-style.md) and
  [`docs/design.md`](../docs/design.md) for UI or visual work; `product-ui-style.md` wins where
  the two disagree.
- [`docs/kition-ui-development.md`](../docs/kition-ui-development.md) for frontend ownership and
  file placement.
- [`docs/kits.md`](../docs/kits.md) for anything that touches kits.
- `contracts/runtime/` before changing client/runtime behavior, and
  [`docs/runtime-development.md`](../docs/runtime-development.md) for the runtime crates.
- [`docs/clipboard.md`](../docs/clipboard.md) when a copy or paste problem needs the clipboard
  inspector.
- [`SECURITY.md`](SECURITY.md) before handling credentials, authentication, updates, or private
  reports.

## Product Name

The product name is **Kition** (kition.ai); the desktop app is **Kition Desktop**. Do not
introduce a historical product name, slug, package name, module name, app ID, environment prefix,
database name, or dotfile directory into code or documentation; `python3 scripts/check-branding.py`
checks it.

## Where the Code Is

| Path | What it holds |
| --- | --- |
| `src/` | The React renderer, organized by feature domain (`src/features/<domain>`) |
| `src-tauri/` | The Tauri desktop shell, its bundle configuration, icons, and what macOS asks the person for (`Info.plist`, `entitlements.mac.plist`) |
| `crates/` | The Rust runtime: `kition-api` and its feature crates, which the shell runs in-process |
| `contracts/` | JSON schemas of the interfaces Kition uses: the runtime HTTP API and the account session (`contracts/runtime/`) and the kit schemas (`contracts/kit/`); see [contracts/README.md](../contracts/README.md) |
| `kits/` | The kit packages Kition ships, pinned in `kits.lock.json`; the kit module registry; the kit colors |
| `features.yaml`, `cases/` | The feature catalogue and its gating tests ([docs/quality.md](../docs/quality.md)) |
| `e2e/` | Playwright black-box tests |
| `docs/` | Product, contributor, design, and runtime documentation; the README's images (`docs/readme/`) |
| `public/` | Static assets and onboarding files; kit packages are fetched into `public/kits/` |
| `scripts/` | Repository checks, kit packaging, and inspection entry points |
| `tooling/` | Build, lint, and test configuration, and the pnpm patch (`tooling/patches/`) |
| `.github/` | Community health files and CI workflows |
| `index.html`, `package.json`, `Makefile`, `Cargo.toml` | The renderer's page, the development and test commands, the kit build targets, and the Cargo workspace |

## Scope

This repository contains the whole desktop app: the React renderer (`src/`),
the Tauri desktop shell (`src-tauri/`), the Rust runtime (`crates/`), the
runtime contracts (`contracts/runtime/`), mocks, fixtures, packaging logic, and
black-box tests.

A change that crosses the renderer and the runtime updates the contract in
`contracts/runtime/`, the renderer mock, and the runtime together. Kits are
developed in separate repositories; Kition ships their published packages,
pinned in `kits/kits.lock.json` (see [docs/kits.md](../docs/kits.md)).

## Technology

| Area | Stack |
| --- | --- |
| Desktop | Tauri 2 (Rust) |
| Runtime | Rust, SQLite |
| Interface | React, TypeScript, Vite |
| Kits | WebAssembly engines in Web Workers, editors in iframes |
| Documents | Marked, Mermaid, KaTeX, highlight.js |
| Data and state | IndexedDB, TanStack Query |
| Testing | Vitest, Playwright |

## Run From Source

Requirements:

- Node.js 24.22.1
- pnpm 10.34.9
- Rust (stable) and the
  [Tauri system prerequisites](https://v2.tauri.app/start/prerequisites/)
  for your platform

```bash
pnpm install --frozen-lockfile
make kit-fetch
pnpm dev
```

`make kit-fetch` downloads the kit packages pinned in `kits/kits.lock.json` into
`public/kits/` and checks each one against the size and checksum of its pin; the kit editors run
from there. A pin names the kit's npm packages, `@kition/<kit>` (fetched from
`KITION_NPM_REGISTRY`, your `~/.npmrc`, then npmjs.org and npmmirror.com); see
[docs/kits.md](../docs/kits.md), section 4b.

`pnpm dev` runs `tauri dev`, which compiles the Tauri desktop shell together with the Rust
runtime in `crates/` and starts the desktop client. The runtime runs in-process; see [docs/runtime-development.md](../docs/runtime-development.md).

For renderer, component, editor, and style work that does not require the
desktop runtime:

```bash
pnpm dev:web
```

The web preview runs the renderer against a mocked runtime and is the fastest
path for most client-side contributions. It starts in a backendless preview
mode, so optional runtime-backed startup requests are skipped while document
editing and visual development remain available. To use an already-running API
instead, set `KITION_API_TARGET` before the same command:

```bash
KITION_API_TARGET=http://127.0.0.1:18101 pnpm dev:web
```

Runtime crates, checks, and rules are documented in
[Runtime development](../docs/runtime-development.md).

## Development Identities

Environment selection is not exposed through Make targets or local release
commands.

| Identity | Source | Portal | Distribution |
| --- | --- | --- | --- |
| `dev` | Local source checkout | Preview by default, locally overridable | Never published |
| `rc` | SemVer prerelease tag | Preview | GitHub prerelease |
| `stable` | Plain SemVer tag | Production | GitHub stable release |

Local builds default to `dev`. Official `rc` and `stable` identities are
injected only by the release workflow after it classifies the immutable tag.

## Testing Model

Public tests must not require production credentials, a private repository, or
network access to the Portal. Browser and desktop end-to-end tests use the
public mock API and isolated temporary desktop state. Desktop specs run the
renderer in Chromium against a mocked `window.kitionDesktop` bridge
(`e2e/helpers/desktopHost.ts`); the native shell is covered by its own Rust
tests.

| Command | Coverage |
| --- | --- |
| `pnpm test` | Full Vitest unit and component suite |
| `pnpm test:desktop:unit` | Desktop bridge, runtime resolution, and packaging contracts |
| `pnpm check:desktop` | Rust format, clippy, and tests of the whole Cargo workspace (`src-tauri/`, `crates/`) |
| `pnpm test:e2e` | Mock-backed renderer black-box flows |
| `pnpm test:desktop:e2e` | Desktop flows against the mocked desktop bridge |
| `pnpm test:table:e2e` | The Note kit's table widget in `KitFrame` (`e2e/note-table-widget.spec.ts`) |
| `pnpm test:ktable:e2e` | The Table kit's package in `KitFrame` (`e2e/table-kit.spec.ts`) |
| `pnpm build:check` | Desktop assets, third-party notices, types, and renderer build |

Feature-specific inspection commands remain available in `package.json` for
Table kit and Agent work.

## Before Opening a Pull Request

Before you finish a change, run:

```bash
pnpm -s typecheck && pnpm -s lint
```

It must exit 0. The full checks and tests (the repository checks, the unit tests, the end-to-end
sweep, and the Rust format, clippy, and tests) run on GitHub in
[`.github/workflows/ci.yml`](workflows/ci.yml) on every pull request and every push to `main`; a
change whose CI run fails is not done. While iterating, run the focused tests of the surface you
changed (the table above). For desktop shell changes, also try the change in `pnpm dev` on a
supported desktop platform.

For visual changes, include a screenshot or screen recording. If an AI coding agent contributed to
the change, include a brief review summary covering platform compatibility, runtime boundaries,
performance, UI quality when applicable, and basic security risks.

## Pull Requests

- Keep changes focused and explain the user-facing behavior they affect.
- Add tests that would catch the reported regression: a bug fix starts with a failing case under
  `cases/regressions/`, and a new feature adds an entry to `features.yaml` with a gating test.
- Never edit an expected result or weaken a test to make it pass ([docs/quality.md](../docs/quality.md)).
- Put shell, routing, and bootstrap glue in `src/app`, reusable controls in `src/components`, and
  business UI and behavior in `src/features/<domain>`. Prefer shared tokens and primitives over
  page-local CSS overrides.
- Support macOS and Windows behavior for desktop changes. Treat browser, filesystem,
  notification, credential, update, and IPC code as trust boundaries, and keep the web preview
  useful when the runtime is not running.
- Do not commit generated output, local configuration, credentials, runtime
  binaries, or host-specific paths.
- Keep repository filenames, documentation, comments, tests, fixtures, and UI
  copy in English.
- Update the runtime contract in `contracts/runtime/` together with the
  renderer and runtime code that depend on it.
- State which platforms and test commands were exercised.

## Release Process

Releases are maintainer-managed through GitHub Actions. Do not add version bumps
or run a local production packaging command for a normal contribution.

1. `Prepare Release` runs the full suite, validates the version, tags the
   release, and creates a draft release.
2. `Publish Release` verifies the draft release, derives the build
   identity from the tag, signs and packages the desktop clients, and publishes
   the release.

`Publish Release` takes two more inputs. `targets` chooses the desktop builds:
`all` (the default) builds every platform, and a single target such as
`darwin-arm64` builds only that one. `publish` (on by default) publishes the
release; with it off, the run uploads the installers and an updater manifest
of the platforms it built to the draft, verifies them, and leaves the release
a draft. A published release has every platform, so `publish` with anything
but `targets: all` is refused. A later run with `targets: all` replaces the
draft's files and publishes it.

Tags with a prerelease component, such as `v0.1.2-beta.1` or `v0.1.2-rc.1`,
produce `rc` builds and GitHub prereleases. Plain tags such as `v0.1.2` produce
`stable` builds. There is no manual test/production selector.

`Test Package` builds installers from a chosen ref with the updater off. By default they stay in
the workflow artifacts. Select `draft` to attach them to an unpublished GitHub draft or
`prerelease` to publish a public test build. Selecting both stops the workflow before it builds.

Security reports must follow [SECURITY.md](SECURITY.md).
