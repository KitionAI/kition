/**
 * Checks the kition command line in the app this machine just packaged (bundled-command.mjs): it is the
 * version kits/cli.lock.json pins, and `Kition --kition-place-command` puts it in the Kition home within
 * ten seconds while a Kition is open, and does nothing while Kition brings no command.
 *
 * Usage: node src-tauri/scripts/check-bundled-command.mjs --target <rust-triple>
 */
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { COMMAND_LOCK, readCommandLock } from '../../scripts/lib/kitionCommand.mjs'
import { describeTarget } from './release-artifacts.mjs'

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..')
const triple = process.argv[process.argv.indexOf('--target') + 1]
const target = describeTarget(triple)
const release = path.join(appDir, 'target', triple, 'release')
const { version } = readCommandLock(path.join(appDir, COMMAND_LOCK))
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'kition command '))

/** The packaged app's program, and the command in it when it can be reached without starting the app. */
function packaged() {
  if (target.os === 'macos') {
    const programs = path.join(release, 'bundle', 'macos', 'Kition.app', 'Contents', 'MacOS')
    return { app: path.join(programs, 'Kition'), command: path.join(programs, 'kition-cli') }
  }
  if (target.os === 'windows') {
    return { app: path.join(release, 'Kition.exe'), command: path.join(release, 'resources', 'bin', 'kition.exe') }
  }
  const image = fs.readdirSync(path.join(appDir, 'dist-desktop')).find((name) => name.endsWith('.AppImage'))
  return { app: path.join(appDir, 'dist-desktop', image) }
}

const { app, command } = packaged()
const environment = (home, on) => ({ ...process.env, APPIMAGE_EXTRACT_AND_RUN: '1', KITION_HOME: home, KITION_ONE_INSTALL: on ? '1' : '' })
const states = (program) => assert.ok(spawnSync(program, ['--version'], { encoding: 'utf8' }).stdout.startsWith(`kition ${version} `), `${program} is not kition ${version}`)

/** `Kition --kition-place-command` in `home`: it ends well, and in time. */
function place(home, on) {
  const args = ['--kition-place-command', `--user-data-dir=${path.join(work, 'data')}`]
  const ran = spawnSync(app, args, { encoding: 'utf8', env: environment(home, on), timeout: 10_000 })
  assert.equal(ran.error, undefined, `it did not end in ten seconds: ${ran.error}`)
  assert.equal(ran.status, 0, ran.stderr)
  return ran.stdout.trim()
}

if (command && target.os === 'macos') {
  // A Mac with an Intel processor builds for Apple's, and cannot run what it built.
  const here = spawnSync(command, ['--version'])
  if (here.error) {
    console.log(`kition-cli is in the app; this machine cannot run it (${here.error.code})`)
    process.exit(0)
  }
}
if (command) states(command)

const home = path.join(work, 'home')
let open
try {
  assert.equal(place(path.join(work, 'off'), false), 'this Kition brings no kition command')
  assert.ok(!fs.existsSync(path.join(work, 'off')))

  open = spawn(app, [`--user-data-dir=${path.join(work, 'open')}`], { env: environment(path.join(work, 'other'), true), stdio: 'ignore' })
  await wait(5000)
  assert.equal(open.exitCode, null, 'Kition did not stay open')
  const answer = place(home, true)
  assert.equal(answer, 'the kition command is in place')
  states(path.join(home, 'desktop', 'bin', target.os === 'windows' ? 'kition.exe' : 'kition'))
  const told = JSON.parse(fs.readFileSync(path.join(home, 'kits', 'host.json'), 'utf8'))
  assert.ok(Object.keys(told.kits).length > 10, `it is told ${Object.keys(told.kits).length} kits`)
  assert.ok(fs.existsSync(told.executable), told.executable)
  console.log(`${answer}: kition ${version}, ${Object.keys(told.kits).length} kits`)
} finally {
  open?.kill()
}
