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
import fs from 'node:fs'
import path from 'node:path'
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
 * What the Windows uninstaller does with it before Kition's files go. An update also runs the uninstaller,
 * and keeps the command, which an app may be about to start.
 */
export const REMOVE_COMMAND_HOOK = ['  ${If} $UpdateMode <> 1', ...runKition('--kition-remove-command').map((line) => `  ${line}`), '  ${EndIf}']
