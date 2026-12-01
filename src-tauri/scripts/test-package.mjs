#!/usr/bin/env node
/**
 * Test packages of Kition Desktop (.github/workflows/test-package.yml): installers built from a
 * chosen commit for testing, which no installed Kition is ever offered as an update. A test build
 * carries no updater key, so it checks for no updates itself (src-tauri/src/updates.rs: "unsigned
 * build"); it has no update archives or signatures; and its pre-release, when one is asked for,
 * holds no update manifest (latest.json) and is never the repository's latest release, which the
 * stable channel reads (releases/latest/download/latest.json). The beta channel reads only the
 * release `updater-beta`, which Publish Release alone writes.
 *
 *   node src-tauri/scripts/test-package.mjs tag --sha <sha> [--date <yyyy-mm-dd>]
 *       the pre-release tag of a test build of commit <sha>: test-<yyyymmdd>-<sha7>
 *   node src-tauri/scripts/test-package.mjs stage --artifacts <dir> --out <dir> --tag <tag>
 *       copies the installers of the downloaded build artifacts into <dir>, named after the tag;
 *       refuses an update manifest, signature or update archive
 *   node src-tauri/scripts/test-package.mjs notes --tag <tag> --sha <sha> --ref <ref> --kits-lock <file> --signed-macos <true|false> [--run <url>]
 *       the pre-release's notes, which say it is a test build
 */
import fs from 'node:fs/promises'
import path from 'node:path'
import process from 'node:process'
import { fileURLToPath } from 'node:url'

/** A test build's tag: `test-`, the UTC date of the build, and the commit's first seven hex digits. */
const TEST_TAG = /^test-\d{8}-[0-9a-f]{7}$/

/** The tag of a test build of the full commit `sha` made on `date`. */
export function testPackageTag(sha, date = new Date()) {
  if (!/^[0-9a-f]{40}$/.test(String(sha))) throw new Error(`not a full commit sha: ${sha}`)
  if (Number.isNaN(date.getTime())) throw new Error('not a date')
  const day = date.toISOString().slice(0, 10).replaceAll('-', '')
  return `test-${day}-${sha.slice(0, 7)}`
}

/** Whether an installed Kition's updater reads or installs `name`: the manifest, a signature, an update archive. */
export function isUpdaterFile(name) {
  return name === 'latest.json' || name.endsWith('.sig') || name.endsWith('.app.tar.gz')
}

/** `Kition-<version>-<os>-<arch><suffix>` (release-artifacts.mjs) as `Kition-<version>-<tag>-<os>-<arch><suffix>`. */
export function testAssetName(name, tag) {
  if (!TEST_TAG.test(tag)) throw new Error(`not a test build tag: ${tag}`)
  const match = name.match(/^Kition-(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)-((?:macos|windows|linux)-(?:arm64|x64)(?:\.dmg|-setup\.exe|\.AppImage))$/)
  if (!match) throw new Error(`not a Kition installer: ${name}`)
  return `Kition-${match[1]}-${tag}-${match[2]}`
}

async function filesUnder(dir) {
  const found = []
  for (const entry of await fs.readdir(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) found.push(...(await filesUnder(full)))
    else if (entry.isFile()) found.push(full)
  }
  return found
}

/**
 * Copies the installers under `artifacts` (each downloaded artifact in its own folder) into `out`
 * under their test names and answers those names, sorted. Refuses anything an updater would read,
 * and an empty build.
 */
export async function stageTestPackage({ artifacts, out, tag }) {
  const files = await filesUnder(artifacts)
  const updater = files.map((file) => path.basename(file)).filter(isUpdaterFile)
  if (updater.length) throw new Error(`a test package holds nothing an updater reads, but the build has ${updater.sort().join(', ')}`)
  if (!files.length) throw new Error(`no installers under ${artifacts}`)
  await fs.mkdir(out, { recursive: true })
  const names = []
  for (const file of files) {
    const name = testAssetName(path.basename(file), tag)
    if (names.includes(name)) throw new Error(`two installers named ${name}`)
    await fs.copyFile(file, path.join(out, name))
    names.push(name)
  }
  return names.sort()
}

/** The notes of a test build's pre-release. */
export function testPackageNotes({ tag, sha, ref, kitsLock, signedMacos, runUrl = '' }) {
  if (!TEST_TAG.test(tag)) throw new Error(`not a test build tag: ${tag}`)
  return [
    '**Test build. Not a release, and not for general use.**',
    '',
    `Kition Desktop built from \`${ref}\` at ${sha} for testing.`,
    '',
    '- No installed Kition is offered this build as an update: it has no update manifest (latest.json) or update signatures, and this pre-release is never the latest release.',
    '- The installed test build checks for no updates itself (it carries no updater key); install the next test build or a release by hand.',
    '- The version it shows is the one in package.json at that commit; it is not a released version.',
    `- Kits: the packages pinned in \`${kitsLock}\` at that commit.`,
    signedMacos ? '- macOS: signed and notarized. Windows: unsigned, so SmartScreen warns before it starts.' : '- macOS: unsigned (open it with Control-click, Open). Windows: unsigned, so SmartScreen warns before it starts.',
    ...(runUrl ? ['', `Built by ${runUrl}.`] : []),
    '',
  ].join('\n')
}

function option(args, flag, { required = true } = {}) {
  const at = args.indexOf(flag)
  const value = at >= 0 ? args[at + 1] : undefined
  if (value === undefined || value.startsWith('--')) {
    if (required) throw new Error(`${flag} is required`)
    return undefined
  }
  return value
}

async function main(argv) {
  const [command, ...args] = argv
  if (command === 'tag') {
    const date = option(args, '--date', { required: false })
    console.log(testPackageTag(option(args, '--sha'), date ? new Date(`${date}T00:00:00Z`) : new Date()))
  } else if (command === 'stage') {
    const names = await stageTestPackage({ artifacts: option(args, '--artifacts'), out: option(args, '--out'), tag: option(args, '--tag') })
    for (const name of names) console.log(name)
  } else if (command === 'notes') {
    process.stdout.write(
      testPackageNotes({
        tag: option(args, '--tag'),
        sha: option(args, '--sha'),
        ref: option(args, '--ref'),
        kitsLock: option(args, '--kits-lock'),
        signedMacos: option(args, '--signed-macos') === 'true',
        runUrl: option(args, '--run', { required: false }),
      }),
    )
  } else {
    throw new Error('usage: test-package.mjs tag|stage|notes ... (see the file header)')
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error instanceof Error ? error.message : String(error))
    process.exit(1)
  })
}
