/**
 * Collects the per-platform build artifacts into one folder, checks that the
 * release is complete, writes the updater manifest next to them, and copies each
 * installer under its name without the version (for `releases/latest/download/...`).
 *
 * Usage: node src-tauri/scripts/stage-release-assets.mjs --artifacts <downloaded>
 *   --out <folder> --version <x.y.z> --tag <vX.Y.Z> --repository <owner/repo>
 *   [--targets <triple>,<triple>]
 *
 * Without `--targets` the release must hold every platform (`releaseTargets`);
 * with it, only the targets named, for a draft that is not published yet.
 */
import fs from 'node:fs/promises'
import path from 'node:path'
import process from 'node:process'
import { fileURLToPath } from 'node:url'
import { buildUpdaterManifest, expectedReleaseAssets, releaseTargets } from './release-artifacts.mjs'

function parseArgs(argv) {
  const values = {}
  for (let index = 0; index < argv.length; index += 2) {
    const key = String(argv[index] || '')
    if (!key.startsWith('--')) throw new Error(`unexpected argument: ${key}`)
    values[key.slice(2)] = String(argv[index + 1] ?? '')
  }
  return values
}

async function walk(root) {
  const entries = await fs.readdir(root, { withFileTypes: true })
  const files = await Promise.all(entries.map((entry) => {
    const fullPath = path.join(root, entry.name)
    return entry.isDirectory() ? walk(fullPath) : [fullPath]
  }))
  return files.flat()
}

/** The targets `--targets` names (comma separated), each a release target; all of them without it. */
export function parseTargets(value) {
  if (!value) return releaseTargets
  const targets = value.split(',').map((target) => target.trim()).filter(Boolean)
  const unknown = targets.filter((target) => !releaseTargets.includes(target))
  if (!targets.length || unknown.length) throw new Error(`unknown release targets: ${unknown.join(', ') || value}`)
  return targets
}

export async function stageReleaseAssets({ artifacts, out, version, tag, repository, targets = releaseTargets }) {
  await fs.mkdir(out, { recursive: true })
  const seen = new Set()
  for (const file of await walk(artifacts)) {
    const name = path.basename(file)
    if (seen.has(name)) throw new Error(`duplicate release asset: ${name}`)
    seen.add(name)
    await fs.copyFile(file, path.join(out, name))
  }
  const missing = expectedReleaseAssets(version, targets).filter((name) => !seen.has(name))
  if (missing.length) throw new Error(`missing release assets: ${missing.join(', ')}`)
  const manifest = await buildUpdaterManifest({ artifactDir: out, version, tag, repository })
  await fs.writeFile(path.join(out, 'latest.json'), JSON.stringify(manifest, null, 2) + '\n')
  return [...seen, 'latest.json'].sort()
}

/**
 * The installer's name without the version (`Kition-1.2.3-macos-arm64.dmg` -> `Kition-macos-arm64.dmg`),
 * or null for a file that is not an installer (update archives, signatures, latest.json).
 */
export function latestInstallerName(name, version) {
  const prefix = `Kition-${version}-`
  if (!name.startsWith(prefix) || !/(\.dmg|-setup\.exe|\.AppImage)$/.test(name)) return null
  return `Kition-${name.slice(prefix.length)}`
}

/**
 * Copies each staged installer under its name without the version, so that
 * `releases/latest/download/Kition-macos-arm64.dmg` always downloads the latest release (the site's
 * download buttons link there). Returns the names written.
 */
export async function stageLatestInstallers({ out, version }) {
  const written = []
  for (const name of (await fs.readdir(out)).sort()) {
    const alias = latestInstallerName(name, version)
    if (!alias) continue
    await fs.copyFile(path.join(out, name), path.join(out, alias))
    written.push(alias)
  }
  return written
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const args = parseArgs(process.argv.slice(2))
    for (const required of ['artifacts', 'out', 'version', 'tag', 'repository']) {
      if (!args[required]) throw new Error(`missing --${required}`)
    }
    const staged = await stageReleaseAssets({ ...args, targets: parseTargets(args.targets) })
    staged.push(...(await stageLatestInstallers({ out: args.out, version: args.version })))
    for (const name of staged) console.log(`[stage-release-assets] ${name}`)
  } catch (error) {
    console.error(`[stage-release-assets] ${error?.message ?? error}`)
    process.exitCode = 1
  }
}
