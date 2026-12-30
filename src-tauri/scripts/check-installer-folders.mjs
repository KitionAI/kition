/**
 * Checks Setup and the uninstaller of Kition in folders an account may and may not change
 * (src-tauri/windows/folder-rights.nsh), in Windows, with a small program in Kition's place
 * (installer-folders/stand-in.rs): the packager makes two versions of Setup from it with the app's own
 * settings, and accounts.ps1 runs them as an administrator Windows keeps without its rights and as a
 * person who is none. It makes these two accounts, so it runs on a computer of the CI only.
 *
 * Usage: node src-tauri/scripts/check-installer-folders.mjs [--build-only]
 *   --build-only   makes the two versions of Setup and runs none, on any system with makensis
 */
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { commandBundle } from './bundled-command.mjs'
import { desktopFileAssociations } from './file-associations.mjs'

const here = path.dirname(fileURLToPath(import.meta.url))
const appDir = path.resolve(here, '..', '..')
const triple = 'x86_64-pc-windows-msvc'
const windows = process.platform === 'win32'
const buildOnly = process.argv.includes('--build-only')
if (!buildOnly && !(windows && process.env.CI)) {
  throw new Error('it makes accounts of the computer: run it in the CI, or with --build-only')
}

const work = path.join(appDir, 'target', 'installer-folders')
const release = path.join(work, 'cargo', triple, 'release')
fs.rmSync(work, { recursive: true, force: true })
fs.mkdirSync(release, { recursive: true })

const program = path.join(release, 'Kition.exe')
if (windows) execFileSync('rustc', ['--edition', '2024', '-O', path.join(here, 'installer-folders', 'stand-in.rs'), '-o', program], { stdio: 'inherit' })
// Elsewhere nothing runs it, and the packager wants a file there.
else fs.writeFileSync(program, 'MZ')

const kitsDir = path.join(work, 'kits')
const manifests = path.join(appDir, 'crates', 'kition-kits', 'tests', 'fixtures', 'kits')
for (const file of fs.readdirSync(manifests)) {
  const folder = path.join(kitsDir, `${path.basename(file, '.json')}-ui`)
  fs.mkdirSync(folder, { recursive: true })
  fs.copyFileSync(path.join(manifests, file), path.join(folder, 'kit.json'))
}
const bundle = {
  createUpdaterArtifacts: false,
  ...desktopFileAssociations({ os: 'windows', kitsDir, configDir: work }),
  ...commandBundle({ os: 'windows', triple, program, entry: program }),
}

/** Setup of `version`. */
function setup(version) {
  const config = path.join(work, 'bundle.conf.json')
  fs.writeFileSync(config, JSON.stringify({ version, bundle }))
  execFileSync(windows ? 'pnpm.cmd' : 'pnpm', ['exec', 'tauri', 'bundle', '--bundles', 'nsis', '--target', triple, '--config', config], {
    cwd: appDir,
    env: { ...process.env, CARGO_TARGET_DIR: path.join(work, 'cargo') },
    shell: windows,
    stdio: 'inherit',
  })
  return path.join(release, 'bundle', 'nsis', `Kition_${version}_x64-setup.exe`)
}

const older = setup('1.0.0')
const newer = setup('1.0.1')
for (const file of [older, newer]) if (!fs.existsSync(file)) throw new Error(`the packager made no ${file}`)
if (!buildOnly) {
  const script = path.join(here, 'installer-folders', 'accounts.ps1')
  execFileSync('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', script, '-Older', older, '-Newer', newer], {
    // PowerShell 7, which the CI starts this from, names its own modules here, and Windows' cannot load them.
    env: { ...process.env, PSModulePath: undefined },
    stdio: 'inherit',
  })
}
