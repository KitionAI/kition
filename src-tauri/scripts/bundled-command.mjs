// The `kition` command line in the installers, for other AI apps (src-tauri/src/command.rs finds it and
// puts it in the Kition home). Where the packager puts it:
//
//   macOS     Kition.app/Contents/MacOS/kition-cli   an external program: the packager signs those with the
//                                                    app, and signs nothing it is merely told to copy
//   Windows   resources\bin\kition.exe, and beside it kition-entry.exe (crates/kition-command)
//   Linux     bin/kition among the app's resources, which the AppImage tool leaves as they are
//
// Never in one folder with Kition's own program under the name `kition`: most disks of macOS and Windows
// take that for the same file.
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { commandFile, commandProblem, fetchCommand } from '../../scripts/lib/kitionCommand.mjs'

/** The npm platform of `describeTarget`'s answer: `darwin-arm64`. */
export function commandPlatform({ os, arch }) {
  return `${{ macos: 'darwin', windows: 'win32', linux: 'linux' }[os]}-${arch}`
}

/** Brings the pinned program for `platform` into `folder` unless it is there; answers its path. */
export async function bringCommand({ pinned, platform, folder, registries, fetchImpl }) {
  if (commandProblem(folder, pinned, platform)) await fetchCommand(pinned, platform, folder, registries, fetchImpl)
  return path.join(folder, commandFile(platform))
}

/** The packager's settings (`bundle`) that take in `program`, and on Windows `entry`. */
export function commandBundle({ os, triple, program, entry }) {
  if (os === 'macos') {
    // The packager wants the target's name in the file's, and takes it out in the app.
    const named = path.join(path.dirname(program), 'kition-cli')
    fs.rmSync(`${named}-${triple}`, { force: true })
    fs.copyFileSync(program, `${named}-${triple}`)
    fs.chmodSync(`${named}-${triple}`, 0o755)
    return { externalBin: [named] }
  }
  if (os === 'windows') return { resources: { [program]: 'resources/bin/kition.exe', [entry]: 'resources/bin/kition-entry.exe' } }
  return { resources: { [program]: 'bin/kition' } }
}

/** Lines of the Windows installer that run the installed Kition with `flag`, and wait no longer than ten seconds. */
const runKition = (flag) => [
  '  Push $0',
  `  nsExec::ExecToLog /TIMEOUT=10000 '"$INSTDIR\\\${MAINBINARYNAME}.exe" ${flag}'`,
  '  Pop $0',
  '  Pop $0',
]

/**
 * What the Windows installer does with it once Kition is installed. Nothing that goes wrong is the
 * installation's: Kition tells it in Settings.
 */
export const PLACE_COMMAND_HOOK = runKition('--kition-place-command')

/**
 * What the Windows uninstaller does with it before Kition's files go. One that runs for an update leaves
 * the command, which an app may be about to start.
 */
export const REMOVE_COMMAND_HOOK = ['  ${If} $UpdateMode <> 1', ...runKition('--kition-remove-command').map((line) => `  ${line}`), '  ${EndIf}']

/** Whether a program did not start for being another processor's: macOS's EBADARCH, which Node has no name for. */
export const otherProcessor = (error) => error?.errno === -86

/** What is wrong with the program at `program`, which is to be `kition` `version`, or null. */
export function versionProblem(program, version) {
  const ran = spawnSync(program, ['--version'], { encoding: 'utf8', timeout: 60_000 })
  if (ran.error || ran.status !== 0) return `it does not run: ${ran.error?.message ?? `it ended with ${ran.status}`}`
  return ran.stdout.startsWith(`kition ${version} `) ? null : 'it is another version'
}

/** What the line of an app in Settings, AI apps gives the command (`line` in crates/kition-command). */
export const lineWords = (app) => ['agent', 'add', app, '--scope', 'user', '--app', app]

/**
 * Runs the line that connects Cursor with the command at `program`, the path that stays, for a person whose
 * home folder is `person`. Answers what is wrong with it, or null when Cursor would start the command there
 * with every word of its registration: the command knows then that it is Cursor, and in which folder.
 */
export function lineProblem(program, person) {
  const ran = spawnSync(program, lineWords('cursor'), { cwd: person, encoding: 'utf8', env: { ...process.env, HOME: person, USERPROFILE: person }, timeout: 60_000 })
  if (ran.error || ran.status !== 0) return `the line does not run: ${ran.error?.message ?? ran.stderr.trim()}`
  let server
  try {
    server = JSON.parse(fs.readFileSync(path.join(person, '.cursor', 'mcp.json'), 'utf8')).mcpServers?.kition
  } catch (error) {
    return `the line connects nothing: ${error.message}`
  }
  const { command = '', args = null } = server ?? {}
  // By the folder: the path itself is a link to one version, which goes with an update.
  const folder = (file) => (fs.existsSync(path.dirname(file)) ? fs.realpathSync.native(path.dirname(file)) : '')
  const starts = path.basename(command) === path.basename(program) && folder(command) === folder(program)
  const words = ['mcp', '--app', 'cursor', '--workspace', '${workspaceFolder}']
  return starts && isDeepStrictEqual(args, words) ? null : `Cursor is told to start ${JSON.stringify({ command, args })}`
}
