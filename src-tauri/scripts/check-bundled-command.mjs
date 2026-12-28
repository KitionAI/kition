/**
 * Checks the kition command line in the app this machine just packaged (bundled-command.mjs), as the
 * people who install it get it: on Windows that is what the installer leaves, without its window, in a
 * folder that goes again.
 *
 * - it is the version kits/cli.lock.json pins;
 * - a Kition that is opened puts it in the Kition home, and so does `Kition --kition-place-command` within
 *   ten seconds while that Kition is open, which the Windows installer has done by itself;
 * - the line of Settings, AI apps connects Cursor with it: what Cursor is told to start changes an Excel
 *   workbook with the kit Kition wants, and still does after an older `@kition/cli` of npm ran its
 *   `kit upgrade` for the same person;
 * - the Windows uninstaller takes it away;
 * - nothing of it happens when it is turned off (`KITION_ONE_INSTALL=0`).
 *
 * Usage: node src-tauri/scripts/check-bundled-command.mjs --target <rust-triple>
 */
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { COMMAND_LOCK, readCommandLock } from '../../scripts/lib/kitionCommand.mjs'
import { lineProblem, otherProcessor, versionProblem } from './bundled-command.mjs'
import { withCommand } from './command-session.mjs'
import { describeTarget } from './release-artifacts.mjs'

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const triple = process.argv[process.argv.indexOf('--target') + 1]
const target = describeTarget(triple)
const windows = target.os === 'windows'
const { version } = readCommandLock(path.join(appDir, COMMAND_LOCK))
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'kition command '))
const home = path.join(work, 'home')

/** The installer in dist-desktop whose name ends in `end`. */
function installer(end) {
  const name = fs.readdirSync(path.join(appDir, 'dist-desktop')).find((file) => file.endsWith(end))
  assert.ok(name, `dist-desktop has no ${end}`)
  return path.join(appDir, 'dist-desktop', name)
}

const environment = (home, on) => ({ ...process.env, APPIMAGE_EXTRACT_AND_RUN: '1', KITION_HOME: home, KITION_ONE_INSTALL: on ? '' : '0' })

/** Runs the Windows installer or uninstaller without its window. Its last word is a folder, never in quotes. */
function silently(program, folder) {
  const ran = spawnSync(program, ['/S', folder], { argv0: `"${program}"`, windowsVerbatimArguments: true, env: environment(home, true), timeout: 180_000 })
  assert.equal(ran.error, undefined, `${program}: ${ran.error}`)
  assert.equal(ran.status, 0, `${program} ended with ${ran.status}`)
}

/** The packaged app's program, and the command in it when it can be reached without starting the app. */
function packaged() {
  if (target.os === 'macos') {
    const programs = path.join(appDir, 'target', triple, 'release', 'bundle', 'macos', 'Kition.app', 'Contents', 'MacOS')
    return { app: path.join(programs, 'Kition'), command: path.join(programs, 'kition-cli') }
  }
  if (windows) {
    const folder = path.join(work, 'Kition')
    silently(installer('-setup.exe'), `/D=${folder}`)
    return { app: path.join(folder, 'Kition.exe'), command: path.join(folder, 'resources', 'bin', 'kition.exe') }
  }
  return { app: installer('.AppImage') }
}

const entryIn = (home) => path.join(home, 'desktop', 'bin', windows ? 'kition.exe' : 'kition')
const toldIn = (home) => path.join(home, 'kits', 'host.json')

const states = (program) => assert.equal(versionProblem(program, version), null, `${program} is not kition ${version}`)

/** `Kition --kition-place-command` in `home`: it ends well, and in time. */
function place(home, on) {
  const args = ['--kition-place-command', `--user-data-dir=${path.join(work, 'data')}`]
  const ran = spawnSync(app, args, { encoding: 'utf8', env: environment(home, on), timeout: 10_000 })
  assert.equal(ran.error, undefined, `it did not end in ten seconds: ${ran.error}`)
  assert.equal(ran.status, 0, ran.stderr)
  return ran.stdout.trim()
}

/**
 * Cursor of `person` starts what it is told to and writes `words` into a workbook, which has them then. The
 * command finds the Kition home by its own path, for Cursor knows none.
 */
async function edits(person, told, words) {
  const { KITION_HOME: _, ...known } = process.env
  const env = { ...known, HOME: person, USERPROFILE: person }
  const server = JSON.parse(fs.readFileSync(path.join(person, '.cursor', 'mcp.json'), 'utf8')).mcpServers.kition
  const workspace = path.join(person, 'My documents')
  const book = path.join(workspace, 'Budget.xlsx')
  fs.mkdirSync(workspace, { recursive: true })
  if (!fs.existsSync(book)) fs.copyFileSync(path.join(appDir, 'crates', 'kition-kits', 'tests', 'fixtures', 'Budget.xlsx'), book)
  const before = fs.readFileSync(book)
  await withCommand({ server, workspace, env }, async (call) => {
    await call('kit_inspect', { path: 'Budget.xlsx' })
    await call('sheet_run', { path: 'Budget.xlsx', steps: [{ command: 'range.setValues', params: { range: 'A2', values: [[words]] } }] })
  })
  assert.ok(!before.equals(fs.readFileSync(book)), 'the workbook is as it was')
  const read = await withCommand({ server, workspace, env }, (call) => call('kit_inspect', { path: 'Budget.xlsx' }))
  assert.equal(read.content.rows[1][1], words)
  const wanted = told.kits.sheet.version
  assert.ok(read.interface.endsWith(`@${wanted}`), `${read.interface} is not the ${wanted} that Kition wants`)
  assert.ok(fs.existsSync(path.join(home, 'apps', 'cursor.seen')), 'Cursor left no note')

  const listed = spawnSync(server.command, ['kit', 'list', '--json'], { encoding: 'utf8', env, timeout: 60_000 })
  assert.equal(listed.status, 0, listed.stderr)
  const kits = Object.fromEntries(JSON.parse(listed.stdout).kits.map((kit) => [kit.name, kit]))
  for (const [name, { version: wants }] of Object.entries(told.kits)) assert.equal(kits[name]?.wanted, wants, name)
  assert.equal(kits.sheet.state, 'downloaded')
}

/** The last `@kition/cli` that knew nothing of a Kition's wishes upgrades the kits of the same Kition home. */
function upgradesWithNpms() {
  const folder = path.join(work, 'npm')
  fs.mkdirSync(folder)
  fs.writeFileSync(path.join(folder, 'package.json'), '{"private":true}')
  const got = spawnSync('npm', ['install', '--no-audit', '--no-fund', '@kition/cli@0.2.12'], { cwd: folder, encoding: 'utf8', shell: windows, timeout: 180_000 })
  assert.equal(got.status, 0, got.stderr)
  const cli = path.join(folder, 'node_modules', '@kition', 'cli')
  const { bin } = JSON.parse(fs.readFileSync(path.join(cli, 'package.json'), 'utf8'))
  const ran = spawnSync(process.execPath, [path.join(cli, bin.kition), 'kit', 'upgrade'], { encoding: 'utf8', env: { ...process.env, KITION_HOME: home }, timeout: 180_000 })
  assert.equal(ran.status, 0, ran.stderr)
}

/** The person's own PATH in Windows, which becomes `next` when it is given. */
function personsPath(next) {
  const script = next === undefined
    ? "[Console]::Out.Write((Get-Item HKCU:\\Environment).GetValue('Path', '', 'DoNotExpandEnvironmentNames'))"
    : "Set-ItemProperty HKCU:\\Environment Path $env:NEXT -Type ExpandString"
  const ran = spawnSync('powershell', ['-NoProfile', '-Command', script], { encoding: 'utf8', env: { ...process.env, NEXT: next ?? '' }, timeout: 60_000 })
  assert.equal(ran.status, 0, ran.stderr)
  return ran.stdout
}

/** Ends the Kition `child`: the uninstaller can delete its files only once it is gone. */
async function end(child) {
  if (child.exitCode !== null || child.signalCode !== null) return
  const gone = once(child, 'exit')
  child.kill()
  await Promise.race([gone, wait(60_000, undefined, { ref: false }).then(() => assert.fail('the open Kition did not end in a minute'))])
}

const { app, command } = packaged()
if (command && target.os === 'macos') {
  // A Mac with an Intel processor builds for Apple's, and cannot run what it built.
  const { error } = spawnSync(command, ['--version'])
  if (otherProcessor(error)) {
    console.log('kition-cli is in the app, for another processor than this machine has')
    process.exit(0)
  }
}
if (command) states(command)

let open
try {
  if (windows) states(entryIn(home))

  const unasked = path.join(work, 'off')
  assert.equal(place(unasked, false), 'this Kition brings no kition command')
  assert.ok(!fs.existsSync(unasked))

  const other = path.join(work, 'other')
  open = spawn(app, [`--user-data-dir=${path.join(work, 'open')}`], { env: environment(other, true), stdio: 'ignore' })
  for (const start = Date.now(); !fs.existsSync(toldIn(other)); await wait(500)) {
    assert.equal(open.exitCode, null, 'Kition did not stay open')
    assert.ok(Date.now() - start < 60_000, 'the Kition that is open did not put its command in place in a minute')
  }
  states(entryIn(other))

  const answer = place(home, true)
  assert.equal(answer, 'the kition command is in place')
  assert.equal(open.exitCode, null, 'Kition did not stay open')
  states(entryIn(home))
  const told = JSON.parse(fs.readFileSync(toldIn(home), 'utf8'))
  assert.ok(Object.keys(told.kits).length > 10, `it is told ${Object.keys(told.kits).length} kits`)
  assert.ok(fs.existsSync(told.executable), told.executable)

  const person = path.join(work, 'person')
  fs.mkdirSync(path.join(person, '.cursor'), { recursive: true })
  assert.equal(lineProblem(entryIn(home), person), null)
  await edits(person, told, 'Rent, by Cursor')
  upgradesWithNpms()
  await edits(person, told, 'Rent, once more')

  if (windows) {
    await end(open)
    // As Settings leaves it when the person turned it on. Only a computer of the CI has nobody's PATH.
    const changes = Boolean(process.env.CI)
    const folder = path.dirname(entryIn(home))
    const before = personsPath()
    if (changes) {
      fs.writeFileSync(path.join(home, 'desktop', 'terminal'), JSON.stringify({ format: 1, entry: true }))
      personsPath(`${before};${folder}`)
    }
    silently(path.join(work, 'Kition', 'uninstall.exe'), `_?=${path.join(work, 'Kition')}`)
    for (const file of [entryIn(home), path.join(home, 'desktop', 'bin', 'current'), toldIn(home)]) assert.ok(!fs.existsSync(file), `the uninstaller left ${file}`)
    const after = personsPath()
    if (changes) personsPath(before)
    assert.equal(after, before, 'the uninstaller left another PATH')
  }
  console.log(`${answer}: kition ${version}, ${Object.keys(told.kits).length} kits`)
} finally {
  open?.kill()
}
