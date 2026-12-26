// The `kition` command line Kition Desktop ships for other AI apps: the npm packages of kition-sdk's
// `@kition/cli`, one for each platform, pinned in kits/cli.lock.json (scripts/pin-kits.mjs `cli`):
//
//     { "scope": "@kition", "version": "0.2.0",
//       "platforms": { "darwin-arm64": { "integrity": "sha512-<base64>", "size": <tarball bytes> }, ... } }
//
// `<scope>/cli-<platform>` holds the program at bin/kition (.exe on Windows). Here: reading and writing
// the pin, pinning a version from the registry, and downloading a platform's program, checked.
import fs from 'node:fs'
import path from 'node:path'
import { checkScope, downloadTarball, firstRegistry, INTEGRITY, npmScope, readVersion, registryVersion, VERSION } from './kitNpm.mjs'
import { extract, PLATFORMS, tarballPin, tarballProblem } from './kitPackages.mjs'

const LOCK_COMMENT =
  'The kition command line Kition Desktop ships, pinned by scripts/pin-kits.mjs cli[@<version>] and downloaded by scripts/fetch-kits.mjs --command. Its packages are <scope>/cli-<platform>.'
/** The pin, in the repository. */
export const COMMAND_LOCK = path.join('kits', 'cli.lock.json')
/** Beside the program: what it was fetched by. */
const STAMP = '.kition-package.json'

/** The program's file name on `platform`. */
export const commandFile = (platform) => (platform.startsWith('win32') ? 'kition.exe' : 'kition')

/** The pin in `file`. Throws, naming every problem, when it cannot be fetched by. */
export function readCommandLock(file) {
  const { $comment: _comment, ...pinned } = JSON.parse(fs.readFileSync(file, 'utf8'))
  const problems = []
  if (Object.keys(pinned).join() !== 'scope,version,platforms') problems.push(`has the fields ${Object.keys(pinned).join(', ')}, not scope, version, platforms`)
  if (!VERSION.test(String(pinned.version))) problems.push(`version ${pinned.version ?? 'missing'} is not a version`)
  try {
    checkScope(pinned.scope, 'scope')
  } catch (error) {
    problems.push(error.message)
  }
  // Every platform: an installer without the command is not Kition's.
  for (const platform of PLATFORMS) {
    const problem = tarballProblem(`platforms.${platform}`, pinned.platforms?.[platform])
    if (problem) problems.push(problem)
  }
  if (problems.length) throw new Error(`${path.basename(file)} pins no kition command; pin it with node scripts/pin-kits.mjs cli:\n  ${problems.join('\n  ')}`)
  return pinned
}

export function writeCommandLock(file, pinned) {
  fs.writeFileSync(file, `${JSON.stringify({ $comment: LOCK_COMMENT, ...pinned }, null, 2)}\n`)
  readCommandLock(file)
}

/** The pin of the command at `version`, or at the registry's latest: `{ registry, pinned }`. */
export async function pinCommand(version, list, { scope = npmScope(), fetchImpl = globalThis.fetch } = {}) {
  checkScope(scope)
  const { registry, value: cli } = await firstRegistry(list, `${scope}/cli@${version ?? 'latest'}`, async (at) => {
    const found = await registryVersion(at, `${scope}/cli`, version ?? 'latest', fetchImpl)
    if (!found) throw new Error('no such version (HTTP 404)')
    return found
  })
  const platforms = {}
  for (const platform of PLATFORMS) {
    const name = `${scope}/cli-${platform}`
    const { dist } = (await readVersion(list, name, cli.version, fetchImpl)).value
    if (!INTEGRITY.test(String(dist?.integrity))) throw new Error(`${name}@${cli.version}: the registry names no npm integrity`)
    platforms[platform] = tarballPin((await downloadTarball(list, name, cli.version, dist.integrity, fetchImpl)).value)
  }
  return { registry, pinned: { scope, version: cli.version, platforms } }
}

const stampOf = (pinned, platform) => ({ scope: pinned.scope, version: pinned.version, platform, integrity: pinned.platforms[platform].integrity })

/** Why the program in `folder` is not the pinned one for `platform`, or null when it is. */
export function commandProblem(folder, pinned, platform) {
  let stamp
  try {
    stamp = JSON.parse(fs.readFileSync(path.join(folder, STAMP), 'utf8'))
  } catch {
    return `the kition command is not in ${folder}; run node scripts/fetch-kits.mjs --command ${folder} --platform ${platform}`
  }
  if (!fs.existsSync(path.join(folder, commandFile(platform)))) return `no ${commandFile(platform)} in ${folder}`
  const differs = Object.entries(stampOf(pinned, platform)).filter(([key, value]) => stamp[key] !== value)
  return differs.length ? `the kition command in ${folder} is not the pinned one (${differs.map(([key, value]) => `${key} ${stamp[key]} instead of ${value}`).join(', ')})` : null
}

/**
 * Downloads the pinned program for `platform` into `folder` from the first registry that serves the
 * pinned bytes, and answers that registry. What is not the pinned package leaves `folder` as it was.
 */
export async function fetchCommand(pinned, platform, folder, list, fetchImpl = globalThis.fetch) {
  const tarball = pinned.platforms[platform]
  if (!tarball) throw new Error(`no kition command for ${platform}: one of ${Object.keys(pinned.platforms).join(', ')}`)
  const name = `${pinned.scope}/cli-${platform}`
  const { registry, value: bytes } = await downloadTarball(list, name, pinned.version, tarball.integrity, fetchImpl)
  if (bytes.length !== tarball.size) throw new Error(`${name}@${pinned.version}: ${bytes.length} bytes; the lock pins ${tarball.size}`)
  const scratch = extract(bytes, 'cli')
  try {
    const manifest = JSON.parse(fs.readFileSync(path.join(scratch, 'package', 'package.json'), 'utf8'))
    if (manifest.name !== name || manifest.version !== pinned.version) throw new Error(`${name}@${pinned.version}: the package is ${manifest.name}@${manifest.version}`)
    const file = commandFile(platform)
    const program = path.join(scratch, 'package', 'bin', file)
    if (!fs.existsSync(program)) throw new Error(`${name}@${pinned.version} holds no bin/${file}`)
    fs.rmSync(folder, { recursive: true, force: true })
    fs.mkdirSync(folder, { recursive: true })
    fs.copyFileSync(program, path.join(folder, file))
    fs.chmodSync(path.join(folder, file), 0o755)
    fs.writeFileSync(path.join(folder, STAMP), `${JSON.stringify(stampOf(pinned, platform), null, 2)}\n`)
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true })
  }
  return registry
}
