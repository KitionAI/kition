#!/usr/bin/env node
// What Kition still carries of kition-sdk as copies. The Kit UI protocol's host side, the Kit Data
// Model, the sync client, the object model and the extension host come from the npm package
// @kition/sdk (/host, /protocol, /kdm, /sync, /script, /script/kits, /extensions,
// /extensions/runtime; tooling/vite.config.ts copies its sandbox and panel pages into
// public/extensions/). This script copies what no npm package ships:
// - the standard's schemas (kit.json, the Kit Process Protocol, the kit tools, the Kits Service
//   API: kition-sdk schemas/), in contracts/kit/;
// - the Rust crates (crates/kition-kdm, the Kit Process Protocol's host side and the kits' MCP
//   server), with manifests written here for this workspace;
// - the example extension the end-to-end tests install (examples/extensions/title-case), in
//   e2e/fixtures/extensions/title-case/.
//
// A revision of kition-sdk from 2026-12-28 on has the shared crates, schemas and cases in its
// submodule base/ (KitionPkg/kition-base). They are read at the commit that revision names, from
// base/ itself when it is checked out, else from ../kition-base (or KITION_BASE).
//
//   node scripts/sync-kit-host.mjs          copy them from ../kition-sdk (or KITION_SDK)
//   node scripts/sync-kit-host.mjs --check  fail when the copy differs (skipped without kition-sdk)
import fs from 'node:fs'
import path from 'node:path'
import os from 'node:os'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const repo = execFileSync('git', ['rev-parse', '--show-toplevel'], { cwd: path.dirname(fileURLToPath(import.meta.url)) }).toString().trim()
const checkout = process.env.KITION_SDK || path.join(repo, '..', 'kition-sdk')
// kition-sdk with one search of a kit's commands, for an open document as for a closed file, on one
// implementation of the comment commands for every kit (an agent's comments are its own, a
// comment is named by its own id), a review of a draft that runs the program a host names (`with_review_programs`),
// one rule for what is unsaved, and one for a link to a file above the document, on
// the one install of the kition command (what a host says of its kits' versions is read
// in one place, `host_pins`; the version of a kit's program that is in use stays when another comes; a
// kit whose kit.json is too large to be read again is not installed; the address of an index is shown without
// its password; a font family is listed by every name its
// file gives it; an answer longer than one message comes in parts; a file the kits share is served with the
// bytes that were checked), on 0.2.2026122615 (a save replaces only what its editor saw, answers its own version and is
// whole on every disk; the file as it was before Kition writes over it is kept as a copy; a draft is merged or
// discarded as it was compared; a run whose kit stopped before the save is an error; a filled template and a
// long read answer in one call), on the 0.2.2026122601 release (a host with its own editors manages the kits' programs
// in the kition command line's store: crates/kition-cli, `shelf`), on what came after the 0.2.12
// release (the fonts and other files the kits bring are kept once for all
// of them, by content, and come from the npm registries when a kit asks for one: crates/kition-resources;
// a file name with a space in it is a path for the kit tools, as one without is;
// a host's fonts are lent to the kits' programs; a preview and an export of an open document run though its kit
// keeps the commands from agents, a host's system run says its steps are in the form the kit's
// tools list, a host's call does not take the agents' notice, a cut page says no wrong place to read
// on, canUndo is the caller's, a step is invalid-params only when the kit names the wrong parameter), on what came after 0.2.11 (a write is refused when the guard could not read all that may
// hold what others changed, and every reference a command names is held; the steps a failed run took
// back tell seconds; a stored value the schema does not allow is told, a kit tool refuses
// an argument it does not take, a kit that did not start in time ends the call, which can be made again, an
// inspect of an open file answers the rows and paragraphs its target names; an agent draft's state is { state, version }, an export of any
// size and of several files, a person's file read with its own loader, which refuses a host's
// snapshot, a draft's comments that were not stored said; the document store is ready for Kition
// Desktop: it moves an older `.kition/docs/` once, by one process, and gives its data a generation, reads a document as one commit while another process writes, takes the checkpoints a copy brings and says when comments do not read; commits exclude each other by commit.lock, a lock's holder is
// asked of the system by its error number, a draft being read is replaced on Windows, agent names in
// one order in a workspace whose JSON maps keep insertion order), on the 0.2.9 release (KitTemplates 1.0, a document-store manifest that holds a
// comments part alone with no KDM state, ObjectId::derived), on the second document-data review
// fixes (headless saves keep a comments part they
// could not bring in and report what they could not keep, the document store reads a comments part
// without its state, a save into a folder with no manifest sets existing data aside), on the
// document-data review fixes (a comments-only `host/kdmStateRead` answer, omit =
// keep and null = delete for the comments part, commentsHome from the manifest's collaboration,
// the document store's set-aside, recognition, the headless comments part, the embed conflict
// merge, Caller::serving), on the follow-ups (a comment whose author is only a name is the
// person's own by that name; OwnComments), phases 6 and 7 (links name their target by fileId; one
// comment permission rule by role) and phases 3 to 5A (KDM state names, the document store, the
// comments part).
const revision = '098527a0ceb47e4cbe947a8d2fa7d22f528062aa'
// What Kition carries on top of `revision`: patches in scripts/kit-host-backports/, made on
// `revision`'s sources and applied in this order before anything is copied. One whose name starts with
// a kition-sdk commit is that commit, and goes when Kition copies a revision that has it.
//
// pinned-kits-font-local-name: fonts.list also has `localName`, the first of a family's other names, for
// a kit's program and its page. The kits that kits/kits.lock.json pins are built on a kition-sdk that
// reads this one name and not `localNames`. It goes once every pinned kit reads `localNames`, which a
// kit built on kition-sdk 6ce3a189 or later does.
//
// unseen-opener: a call on a file no editor has open opens it out of the person's sight, when the host does
// that (`KitManager::with_unseen_opener`), and a window's documents say which of them the person sees. It is
// kition-base's own change (its case regressions/issue-agent-read-opens-a-tab), and goes when Kition copies a
// revision whose shared crates have it.
//
// new-kits: the kit of websites and apps is Mockup (`kit.mockup`), as kition-base's commits d9814948 and 20d7b3bb
// have it in the kits' MCP server (the sound of a prototype's MP4 among it), and the manifests of Design and Music,
// which are kits now. It goes when Kition copies a revision whose shared crates know the three.
const backports = ['pinned-kits-font-local-name.patch', 'unseen-opener.patch', 'new-kits.patch']
let sdk = checkout
if (fs.existsSync(path.join(checkout, '.git'))) {
  sdk = fs.mkdtempSync(path.join(os.tmpdir(), 'kition-sdk-snapshot-'))
  process.on('exit', () => fs.rmSync(sdk, { recursive: true, force: true }))
  const shared = ['crates', 'schemas', 'cases/regressions/issue-live-plan-state/steps.json', '.clippy.toml', '.rustfmt.toml']
  /** Writes `paths` of `commit` into the snapshot: those the commit has. */
  const extract = (from, commit, paths) => {
    const there = execFileSync('git', ['ls-tree', '--name-only', commit, '--', ...paths], { cwd: from }).toString().split('\n').filter(Boolean)
    execFileSync('tar', ['-x', '-C', sdk], { input: execFileSync('git', ['archive', commit, ...there], { cwd: from, maxBuffer: 64 << 20 }) })
  }
  extract(checkout, revision, ['Cargo.toml', 'examples/extensions/title-case', ...shared])
  const base = execFileSync('git', ['ls-tree', revision, '--', 'base'], { cwd: checkout }).toString().match(/^160000 commit ([0-9a-f]{40})\t/)?.[1]
  if (base) {
    const submodule = path.join(checkout, 'base')
    const from = [submodule, process.env.KITION_BASE || path.join(repo, '..', 'kition-base')].find((dir) => fs.existsSync(path.join(dir, '.git')))
    if (!from) throw new Error(`kition-sdk ${revision} has its shared crates in KitionPkg/kition-base: check that repository out beside this one, or set KITION_BASE`)
    extract(from, base, shared)
  }
  for (const name of backports) execFileSync('git', ['apply', path.join(repo, 'scripts', 'kit-host-backports', name)], { cwd: sdk })
}
if (!fs.existsSync(path.join(sdk, 'schemas')) || !fs.existsSync(path.join(sdk, 'crates/kition-kdm'))) {
  if (process.argv.includes('--check')) {
    console.log(`SKIP kit schema, Rust crate, and example extension copies: no kition-sdk at ${sdk}`)
    process.exit(0)
  }
  console.error(`no kition-sdk at ${sdk}; set KITION_SDK`)
  process.exit(1)
}
// The version the copied crates tell a kit they are (`client.version` at `kit.initialize`): kition-sdk's, whose code they
// are. A kit refuses a Kition older than it works with, and this workspace's own crates have no version.
const sdkVersion = fs.readFileSync(path.join(sdk, 'Cargo.toml'), 'utf8').match(/^\[workspace\.package\]\nversion = "([^"]+)"$/m)?.[1]
if (!sdkVersion) throw new Error('kition-sdk Cargo.toml names no version')
const header = (source) => `// Copied from kition-sdk ${source} by scripts/sync-kit-host.mjs; change it there, not here.\n`
// Kition denies unwrap and expect in its own code; kition-sdk does not, and its copied crates
// follow its lints: each crate root (a library, a program, a test) allows them, but for a lint
// the file already allows itself (clippy refuses an attribute that names a lint twice). It also
// allows clippy's result_large_err: this workspace's serde_json map keeps insertion order
// (`preserve_order`), which makes it larger than in kition-sdk, so kition-sdk's error types cross
// the lint's size limit here only.
const crateRoot = (relative) => ['src/lib.rs', 'src/main.rs'].includes(relative) || /^src\/bin\/[^/]+\.rs$/.test(relative) || relative.startsWith('tests/')
const allowUnwrap = (relative, text) => {
  if (!crateRoot(relative)) return ''
  const lints = ['clippy::unwrap_used', 'clippy::expect_used', 'clippy::result_large_err'].filter((lint) => !new RegExp(`^#!\\[allow\\([^)]*${lint}\\b`, 'm').test(text))
  return lints.length ? `#![allow(${lints.join(', ')})]\n` : ''
}
// This English-only repository holds no CJK text, also not as an escape:
// a char literal escaping a CJK code point in a copied source becomes the same char built from
// its number, and a string literal escaping some becomes the same string formatted from their
// numbers (`&*format!(..)`, a &str for the expression it stands in), one run of them a `{}`.
const cjk = (code) => (code >= 0x3400 && code <= 0x9fff) || (code >= 0xf900 && code <= 0xfaff) || (code >= 0x20000 && code <= 0x2fa1f) || (code >= 0x3040 && code <= 0x31ff) || (code >= 0xac00 && code <= 0xd7af)
const numberedChar = (hex) => `char::from_u32(0x${hex}).unwrap_or(char::REPLACEMENT_CHARACTER)`
const numberedString = (literal, body) => {
  const runs = []
  const pieces = body.match(/\\u\{[0-9a-fA-F]{1,6}\}|\\.|[{}]|[^\\{}]+/g) ?? []
  let format = ''
  for (const piece of pieces) {
    const hex = piece.match(/^\\u\{([0-9a-fA-F]{1,6})\}$/)?.[1]
    if (hex !== undefined && cjk(Number.parseInt(hex, 16))) {
      if (format.endsWith('{}') && runs.at(-1)?.open) runs.at(-1).codes.push(`0x${hex}`)
      else {
        runs.push({ codes: [`0x${hex}`], open: true })
        format += '{}'
      }
      continue
    }
    if (runs.length) runs.at(-1).open = false
    format += piece === '{' ? '{{' : piece === '}' ? '}}' : piece
  }
  const args = runs.map(({ codes }) => `[${codes.join(', ')}].into_iter().filter_map(char::from_u32).collect::<String>()`)
  return runs.length ? `&*format!("${format}", ${args.join(', ')})` : literal
}
const numberedCjk = (text) =>
  text
    .replace(/'\\u\{([0-9a-fA-F]{1,6})\}'/g, (literal, hex) => (cjk(Number.parseInt(hex, 16)) ? numberedChar(hex) : literal))
    .split('\n')
    .map((line) => (/\\u\{/.test(line) ? line.replace(/"((?:[^"\\\n]|\\.)*)"/g, numberedString) : line))
    .join('\n')
const files = [
  // JSON has no comments; the schema's $id names its source.
  { source: 'schemas/kit.schema.json', out: 'contracts/kit/kit.schema.json', rewrite: (text) => text },
]

// The example extension, which the end-to-end tests install.
for (const name of ['extension.json', 'extension.mjs', 'panel.html']) {
  files.push({ source: `examples/extensions/title-case/${name}`, out: `e2e/fixtures/extensions/title-case/${name}`, binary: true })
}
// A copied crate's manifest from its features (or, without any, its dependencies) on: Kition writes
// the [package] and [lints] sections itself.
const manifestSections = (text) =>
  text.slice(Math.min(...['[features]', '[dependencies]'].map((heading) => text.indexOf(heading)).filter((at) => at >= 0)))
// The Rust KDM (crates/kition-kdm): its sources and tests, unchanged but for the schemas' place (its
// conformance check embeds kition-sdk `schemas/shared-types.json`, here `contracts/kit/`), so they
// run against this workspace's dependency features (serde_json `preserve_order`), with a manifest
// written here.
const rustKdm = 'crates/kition-kdm'
// Tests that kition-sdk runs and this repository does not carry: nested_text.rs reads one of
// kition-sdk's regression cases (cases/regressions/issue-29-nested-text) and, like
// kition-kits' tests/draft_compare.rs, inserts CJK text, which this English-only repository
// does not hold. cross_language.rs compares a change export with its fixture as pretty-printed JSON,
// whose key order follows serde_json's map: sorted in kition-sdk, insertion order here
// (`preserve_order`), so equal changes print differently; kition-sdk runs it.
const rustSkipped = new Set([`${rustKdm}/tests/nested_text.rs`, `${rustKdm}/tests/cross_language.rs`, 'crates/kition-kits/tests/draft_compare.rs'])
// The sources' own folders (src/store/) too, and the tests' modules (tests/large/); the tests'
// fixtures folder is copied below.
const sourceDirs = (dir) => [dir, ...fs.readdirSync(path.join(sdk, rustKdm, dir), { withFileTypes: true }).filter((entry) => entry.isDirectory() && `${dir}/${entry.name}` !== 'tests/fixtures').sort((a, b) => a.name.localeCompare(b.name)).flatMap((entry) => sourceDirs(`${dir}/${entry.name}`))]
const rustKdmSourceDirs = [...sourceDirs('src'), ...sourceDirs('tests')]
for (const dir of rustKdmSourceDirs) {
  for (const name of fs.readdirSync(path.join(sdk, rustKdm, dir)).filter((name) => name.endsWith('.rs') && !rustSkipped.has(`${rustKdm}/${dir}/${name}`)).sort()) {
    const source = `${rustKdm}/${dir}/${name}`
    files.push({ source, out: source, rewrite: (text) => header(source) + allowUnwrap(`${dir}/${name}`, text) + numberedCjk(schemaPlace(text)) })
  }
}
// The ts-*.json fixtures are the TypeScript fixtures' states as non-ASCII JSON, which this
// English-only repository does not carry; the Rust tests compare their SHA-256 (ts-*.sha256) instead.
const skippedFixtures = new Set(['ts-page.json', 'ts-shallow.json', 'ts-new-document.json', 'ts-shallow-export.json', 'ts-content.json'])
// The fixtures folder may hold folders of its own (tests/fixtures/content/).
const rustKdmFixtureDirs = []
const copyFixtures = (relative) => {
  rustKdmFixtureDirs.push(relative)
  for (const entry of fs.readdirSync(path.join(sdk, relative), { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    if (entry.isDirectory()) copyFixtures(`${relative}/${entry.name}`)
    else if (entry.isFile() && !skippedFixtures.has(entry.name)) files.push({ source: `${relative}/${entry.name}`, out: `${relative}/${entry.name}`, binary: true })
  }
}
copyFixtures(`${rustKdm}/tests/fixtures`)
// kition-sdk's lint (unwrap and expect allowed in tests) and format configurations, for this crate only.
files.push({ source: '.clippy.toml', out: `${rustKdm}/.clippy.toml`, binary: true })
files.push({ source: '.rustfmt.toml', out: `${rustKdm}/.rustfmt.toml`, binary: true })
files.push({
  source: `${rustKdm}/Cargo.toml`,
  out: `${rustKdm}/Cargo.toml`,
  rewrite: (text) => {
    const dependencies = manifestSections(text)
    return `# Copied from kition-sdk ${rustKdm} by scripts/sync-kit-host.mjs; change it there, not here.
[package]
name = "kition-kdm"
description = "Kit Data Model: the typed, replicated document model every Kition kit declares its document in."
version = "${sdkVersion}"
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish.workspace = true

[lints]
workspace = true

${dependencies}`
  },
})
// The Kit Process Protocol's host side and the kits' MCP server (crates/kition-kit-process-protocol,
// kition-kit-host, kition-kit-mock, kition-kits, with kition-kits-mcp), the kit side the mock
// kit is built on (kition-kit), and what kition-kits builds on: the workspace's document data
// (kition-document-store, `.kition/data/`), the shared value types (kition-office-core) and the
// Kition package templates are instantiated from (kition-package): their
// sources, tests, and fixtures, unchanged but for the schemas'
// place (kition-sdk `schemas/`, here `contracts/kit/`), with manifests written here. Kition serves
// them over HTTP in crates/kition-kits-http.
const rustKitCrates = ['crates/kition-kit', 'crates/kition-kit-process-protocol', 'crates/kition-kit-host', 'crates/kition-kit-mock', 'crates/kition-kits', 'crates/kition-document-store', 'crates/kition-office-core', 'crates/kition-package', 'crates/kition-fontbook', 'crates/kition-resources', 'crates/kition-cli']
const schemaPlace = (text) =>
  text
    .replaceAll('../../../cases/regressions/issue-live-plan-state/steps.json', 'fixtures/live-plan-state.json')
    .replaceAll('../../../schemas/', '../../../contracts/kit/')
    .replaceAll('/../../schemas/', '/../../contracts/kit/')
    .replaceAll('`schemas/kit-process-protocol.schema.json`', '`contracts/kit/kit-process-protocol.schema.json`')
    .replaceAll('schemas/mcp-tools.schema.json', 'contracts/kit/mcp-tools.schema.json')
    .replaceAll('schemas/kits-service.schema.json', 'contracts/kit/kits-service.schema.json')
const walk = (dir, prefix = '') =>
  fs
    .readdirSync(path.join(dir, prefix), { withFileTypes: true })
    .sort((a, b) => a.name.localeCompare(b.name))
    .flatMap((entry) => {
      const relative = prefix ? `${prefix}/${entry.name}` : entry.name
      if (entry.isDirectory()) return entry.name === 'target' ? [] : walk(dir, relative)
      return entry.name === '.DS_Store' ? [] : [relative]
    })
// kition-kits' tests/hosts.rs runs kition-sdk's host examples (examples/hosts: Python, Node, Go),
// which this repository does not carry; it is kition-sdk's test of its examples, not of the host.
rustSkipped.add('crates/kition-kits/tests/hosts.rs')
// kition-kits' tests/sdk_kits.rs is Kition's own: kition-sdk's copy tests the Note kit alone, and
// Kition's cases also run it on the kits Kition ships (the Mockup kit's previews, exports, object
// model, and linked libraries among them), with these fixtures.
rustSkipped.add('crates/kition-kits/tests/sdk_kits.rs')
// The copied live editor test reads this command sequence.
files.push({ source: 'cases/regressions/issue-live-plan-state/steps.json', out: 'crates/kition-kits/tests/fixtures/live-plan-state.json', binary: true })
const kitionOwned = new Set([
  'crates/kition-kits/tests/sdk_kits.rs',
  ...[
    'App.kmockup',
    'Budget.xlsx',
    'Design System.kmockup',
    'Edit.kfilm',
    'Letter.docx',
    'Motion.kmotion',
    'Page.html',
    'Plan.dxf',
    'Plan.kboard',
    'Report.pdf',
    'Room.kscene',
    'Poster.kdesign',
    'Screen.kmockup',
    'Slide.kslide',
    'Song.kmusic',
    'Tasks.ktable',
  ].map((name) => `crates/kition-kits/tests/fixtures/${name}`),
])
// kition-kit, which the mock kit is built on, is carried for its sources alone: its tests and
// examples, like kition-kdm's cross_language.rs, expect serde_json's sorted maps, which this
// workspace does not have (`preserve_order`), so kition-sdk runs them and the manifest written here
// runs no test of its library. kition-office-core, which kition-kits needs for its shared value
// types alone, and kition-fontbook, whose tests hold CJK text, are carried the same way: kition-sdk
// runs their tests and examples.
const sourcesOnly = new Set(['crates/kition-kit', 'crates/kition-office-core', 'crates/kition-fontbook'])
// The kition command line's library without its feature `program`: the kit store under ~/.kition alone,
// which Kition Desktop shows and manages (crates/kition-api/src/kit_programs.rs). The command itself, its
// gateway and what only they build on are not carried, nor its tests, which kition-sdk runs.
const kitionCli = 'crates/kition-cli'
const kitionCliSources = new Set(['lib', 'editors', 'fetch', 'home', 'host_pins', 'index', 'resources', 'shelf', 'store'].map((name) => `src/${name}.rs`))
sourcesOnly.add(kitionCli)
/**
 * A source without the modules only `program` has (rustfmt reads a module's file whatever its `cfg`) and
 * without its tests, the last of the file (they need crates and schemas that are not here).
 */
const storeSource = (text) => text.replace(/^#\[cfg\(feature = "program"\)\]\npub mod \w+;\n/gm, '').replace(/\n#\[cfg\(test\)\]\nmod tests \{\n[\s\S]*\n\}\n$/, '')
/** The manifest's features and dependencies without `program`'s own, whose crates are not here. */
const storeManifest = (text) =>
  text
    .slice(text.indexOf('[dependencies]'), text.indexOf('[dev-dependencies]'))
    .split('\n')
    .filter((line) => !line.includes('optional = true') && !line.startsWith('#'))
    .join('\n')
    // The shared crates are beside it here, not in kition-sdk's submodule.
    .replaceAll('path = "../../base/crates/', 'path = "../')
    .replace(/^/, '[features]\n# Its own sources name it; what it adds is not carried here.\nprogram = []\n\n')
const rustKitDirs = []
for (const crate of rustKitCrates) {
  const relatives = walk(path.join(sdk, crate)).filter((relative) => (crate !== kitionCli || relative === 'Cargo.toml' || kitionCliSources.has(relative)) && !rustSkipped.has(`${crate}/${relative}`) && (!sourcesOnly.has(crate) || relative === 'Cargo.toml' || relative.startsWith('src/')))
  for (const relative of relatives) {
    if (relative === 'Cargo.toml') continue
    const source = `${crate}/${relative}`
    if (relative.endsWith('.rs')) files.push({ source, out: source, rewrite: (text) => header(source) + allowUnwrap(relative, text) + schemaPlace(crate === kitionCli ? storeSource(text) : text) })
    else files.push({ source, out: source, binary: true })
  }
  for (const dir of new Set(relatives.map((relative) => path.posix.dirname(relative)).filter((dir) => dir !== '.'))) {
    rustKitDirs.push({ dir: `${crate}/${dir}`, ext: dir.includes('fixtures') ? '' : '.rs', all: dir.includes('fixtures') })
  }
  files.push({ source: '.clippy.toml', out: `${crate}/.clippy.toml`, binary: true })
  files.push({ source: '.rustfmt.toml', out: `${crate}/.rustfmt.toml`, binary: true })
  files.push({
    source: `${crate}/Cargo.toml`,
    out: `${crate}/Cargo.toml`,
    rewrite: (text) => {
      const field = (key) => text.match(new RegExp(`^${key} = "(.*)"$`, 'm'))?.[1] ?? ''
      const rest = crate === kitionCli ? storeManifest(text) : text.slice(text.indexOf('\n', text.indexOf('[lints]')) + 1).replace(/^workspace = true\n+/, '')
      return `# Copied from kition-sdk ${crate}/Cargo.toml by scripts/sync-kit-host.mjs; change it there, not here.
[package]
name = "${field('name')}"
description = "${field('description')}"
version = "${sdkVersion}"
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish.workspace = true

[lints]
workspace = true
${sourcesOnly.has(crate) ? '\n[lib]\ntest = false\ndoctest = false\n' : ''}
${rest}`
    },
  })
}
// The Kit Process Protocol's schema, the kit tools' schemas, the Kits Service API's schema
// (`kition-kits serve`), and the shared types the KDM checks schemas against (kition-sdk `schemas/`).
for (const name of ['kit-process-protocol.schema.json', 'mcp-tools.schema.json', 'kits-service.schema.json', 'shared-types.json']) {
  files.push({ source: `schemas/${name}`, out: `contracts/kit/${name}`, rewrite: (text) => text })
}
// A copy whose source file is gone is stale too. Only files this script wrote (they start
// with its header, or sit in the copied fixtures folder) count, so a hand-written file is never
// removed.
const copyDirs = [
  ...rustKdmSourceDirs.map((dir) => ({ dir: `${rustKdm}/${dir}`, ext: '.rs' })),
  ...rustKdmFixtureDirs.map((dir) => ({ dir, ext: '', all: true })),
  ...rustKitDirs,
]
const copies = new Set(files.map((file) => file.out))
const copiedHere = (file) => fs.readFileSync(file, 'utf8').startsWith('// Copied from kition-sdk ')
const kdmOrphans = copyDirs.flatMap(({ dir, ext, all }) => {
  const full = path.join(repo, dir)
  if (!fs.existsSync(full)) return []
  return fs
    .readdirSync(full, { withFileTypes: true })
    .filter((entry) => entry.isFile() && entry.name.endsWith(ext) && !copies.has(`${dir}/${entry.name}`))
    .filter((entry) => !kitionOwned.has(`${dir}/${entry.name}`))
    .filter((entry) => all || copiedHere(path.join(full, entry.name)))
    .map((entry) => `${dir}/${entry.name}`)
})

let stale = 0
for (const name of kdmOrphans) {
  if (process.argv.includes('--check')) {
    console.log(`FAIL ${name} has no source in kition-sdk; run node scripts/sync-kit-host.mjs`)
    stale += 1
  } else {
    fs.rmSync(path.join(repo, name))
    console.log(`removed ${name}`)
  }
}
for (const file of files) {
  const out = path.join(repo, file.out)
  const wanted = file.binary
    ? fs.readFileSync(path.join(sdk, file.source))
    : Buffer.from(file.rewrite(fs.readFileSync(path.join(sdk, file.source), 'utf8')))
  const current = fs.existsSync(out) ? fs.readFileSync(out) : Buffer.alloc(0)
  if (current.equals(wanted)) continue
  if (process.argv.includes('--check')) {
    console.log(`FAIL ${file.out} differs from kition-sdk ${file.source}; run node scripts/sync-kit-host.mjs`)
    stale += 1
  } else {
    fs.mkdirSync(path.dirname(out), { recursive: true })
    fs.writeFileSync(out, wanted)
    console.log(`wrote ${file.out}`)
  }
}
if (stale) process.exit(1)
if (process.argv.includes('--check')) console.log('PASS kit schema, Rust crate, and example extension copies match kition-sdk')
