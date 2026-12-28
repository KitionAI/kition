#!/usr/bin/env node
// Finds a runner pool's build of a kit's packages that a kit's own Package run
// (.github/workflows/kit-package.yml) may take instead of building them again (docs/kits.md,
// section 4b, "Runner pools"). A pool's dry run (`package.yml` of <pool>, named
// `package <kit> <commit> dry-run`, scripts/kit-package-pool.yml) builds, packs and checks every
// package with the same reusable workflow, and keeps them as its artifacts `npm-ui` and
// `npm-<platform>`; the run that publishes them is then the kit's own, with npm provenance.
//
//   node scripts/kit-package-prebuilt.mjs find --kit <kit> --commit <sha> --ui <publish|published> \
//     --platforms <json> --matrix <json> [--pools <file>]
//   node scripts/kit-package-prebuilt.mjs ui --package-json <file> --kit <kit> --version <v> --commit <sha> --repository <owner/name> --scope <@scope>
//   node scripts/kit-package-prebuilt.mjs headless --dir <folder> --kit <kit> --platform <p> --version <v> --commit <sha> --repository <owner/name> --scope <@scope> --kit-json <file>
//
// `ui` and `headless` check a downloaded package before the run takes it (exit 1 naming the first
// problem): its package.json names the package, the version, the kit's repository and the commit
// (`kition.build.commit`); a headless folder holds exactly README.md, kit.json (the kit's kit.json
// at the commit, byte for byte), package.json and the executable, which is an executable of the
// platform (Mach-O, ELF or PE of its CPU, read from the file's header); for a kit at level
// agent-ready or agent-ready-complete also agent/checks.json and agent/guide.md (when the kit has
// it), byte for byte the kit's files beside its kit.json (KHP K17); and for a kit whose repository
// has resources.lock.json that file, byte for byte.
//
// `find` looks at the pools of --pools (default scripts/kit-ci-pools.json) for successful dry runs of
// exactly that kit and commit, newest first, and takes the first whose artifacts hold every
// package the plan wants (`npm-ui` when --ui is publish, `npm-<platform>` for each of --platforms),
// none expired, each downloadable with GH_TOKEN (the run's GITHUB_TOKEN: asked for each artifact's
// zip, which must answer with a redirect). Then it prints, as `key=value` lines for
// $GITHUB_OUTPUT: prebuilt_repo, prebuilt_run, and prebuilt_matrix (--matrix with the macOS
// platforms on ubuntu-latest, where their package is only checked, not built). Otherwise it prints
// nothing and the run builds everything as without pools. It never fails the run: every problem
// is a line on stderr and an empty answer.
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const api = process.env.GITHUB_API_URL || 'https://api.github.com'
const token = process.env.GH_TOKEN || ''

const args = process.argv.slice(2)
const flag = (name, fallback) => {
  const at = args.indexOf(name)
  if (at < 0 || args[at + 1] === undefined) {
    if (fallback !== undefined) return fallback
    throw new Error(`needs ${name}`)
  }
  return args[at + 1]
}

async function get(url, init = {}) {
  return fetch(url, { ...init, headers: { Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28', ...(token ? { Authorization: `Bearer ${token}` } : {}), ...(init.headers ?? {}) } })
}

async function json(url) {
  const response = await get(url)
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`)
  return response.json()
}

export async function findPrebuilt({ kit, commit, ui, platforms, pools, log = (line) => process.stderr.write(`${line}\n`) }) {
  const wanted = [...(ui === 'publish' ? ['npm-ui'] : []), ...platforms.map((platform) => `npm-${platform}`)]
  if (!wanted.length) return null
  const title = `package ${kit} ${commit} dry-run`
  const runs = []
  for (const pool of pools) {
    try {
      const page = await json(`${api}/repos/${pool}/actions/workflows/package.yml/runs?status=success&event=workflow_dispatch&per_page=100`)
      for (const run of page.workflow_runs ?? []) {
        if (run.display_title === title && run.status === 'completed' && run.conclusion === 'success' && run.path === '.github/workflows/package.yml') runs.push({ pool, run })
      }
    } catch (error) {
      log(`${pool}: ${error.message}; not used`)
    }
  }
  runs.sort((a, b) => String(b.run.created_at).localeCompare(String(a.run.created_at)) || b.run.id - a.run.id)
  if (!runs.length) log(`no successful run named '${title}' in ${pools.join(', ') || 'no pool'}`)
  for (const { pool, run } of runs) {
    try {
      const listed = await json(`${api}/repos/${pool}/actions/runs/${run.id}/artifacts?per_page=100`)
      const byName = new Map((listed.artifacts ?? []).filter((artifact) => !artifact.expired).map((artifact) => [artifact.name, artifact]))
      const lacking = wanted.filter((name) => !byName.has(name))
      if (lacking.length) {
        log(`${pool} run ${run.id}: no artifact ${lacking.join(', ')}; not used`)
        continue
      }
      for (const name of wanted) {
        const response = await get(`${api}/repos/${pool}/actions/artifacts/${byName.get(name).id}/zip`, { redirect: 'manual' })
        if (response.status !== 302) throw new Error(`artifact ${name} cannot be downloaded with this run's token (HTTP ${response.status})`)
      }
      log(`${pool} run ${run.id} (${run.html_url}) built ${wanted.join(', ')} of ${kit} ${commit}`)
      return { repo: pool, run: run.id }
    } catch (error) {
      log(`${pool} run ${run.id}: ${error.message}; not used`)
    }
  }
  return null
}

/** The matrix with the macOS platforms on ubuntu-latest: their prebuilt packages are only checked. */
export function prebuiltMatrix(matrix) {
  return matrix.map((entry) => (entry.platform.startsWith('darwin-') ? { ...entry, runner: 'ubuntu-latest' } : entry))
}

/** The list of a kit's resource files, beside its kit.json. */
const LOCK_FILE = 'resources.lock.json'

const PLATFORM_FORMATS = {
  'darwin-arm64': 'Mach-O arm64',
  'darwin-x64': 'Mach-O x86_64',
  'linux-arm64': 'ELF aarch64',
  'linux-x64': 'ELF x86-64',
  'win32-x64': 'PE x86-64',
}

/** The executable format of a file's header: `Mach-O <cpu>`, `ELF <machine>`, `PE <machine>`, or `unknown`. */
export function executableFormat(bytes) {
  if (bytes.length >= 8 && bytes.readUInt32LE(0) === 0xfeedfacf) {
    const cpu = bytes.readUInt32LE(4)
    return cpu === 0x0100000c ? 'Mach-O arm64' : cpu === 0x01000007 ? 'Mach-O x86_64' : `Mach-O cpu ${cpu}`
  }
  if (bytes.length >= 20 && bytes.readUInt32BE(0) === 0x7f454c46 && bytes[4] === 2) {
    const machine = bytes.readUInt16LE(18)
    return machine === 183 ? 'ELF aarch64' : machine === 62 ? 'ELF x86-64' : `ELF machine ${machine}`
  }
  if (bytes.length >= 0x40 && bytes.toString('latin1', 0, 2) === 'MZ') {
    const at = bytes.readUInt32LE(0x3c)
    if (bytes.length >= at + 6 && bytes.toString('latin1', at, at + 4) === 'PE\0\0') {
      const machine = bytes.readUInt16LE(at + 4)
      return machine === 0x8664 ? 'PE x86-64' : `PE machine ${machine}`
    }
  }
  return 'unknown'
}

function checkPackageJson(manifest, { name, version, commit, repository, role, platform }) {
  const problems = []
  if (manifest.name !== name) problems.push(`name is ${manifest.name}, not ${name}`)
  if (manifest.version !== version) problems.push(`version is ${manifest.version}, not ${version}`)
  const url = `git+https://github.com/${repository}.git`
  if (manifest.repository?.url !== url) problems.push(`repository.url is ${manifest.repository?.url}, not ${url}`)
  if (manifest.kition?.build?.commit !== commit) problems.push(`kition.build.commit is ${manifest.kition?.build?.commit}, not ${commit}`)
  if (manifest.kition?.role !== role) problems.push(`kition.role is ${manifest.kition?.role}, not ${role}`)
  if (platform && manifest.kition?.platform !== platform) problems.push(`kition.platform is ${manifest.kition?.platform}, not ${platform}`)
  return problems
}

export function checkUi({ manifest, kit, version, commit, repository, scope }) {
  const problems = checkPackageJson(manifest, { name: `${scope}/${kit}`, version, commit, repository, role: 'ui' })
  for (const key of ['sdkCommit', 'tesseraCommit', 'fontsCommit']) {
    if (!/^[0-9a-f]{40}$/.test(manifest.kition?.build?.[key] ?? '')) problems.push(`kition.build.${key} is ${manifest.kition?.build?.[key]}, not a commit`)
  }
  return problems
}

export function checkHeadless({ dir, kit, platform, version, commit, repository, scope, kitJson }) {
  const exe = `kition-${kit}${platform.startsWith('win32-') ? '.exe' : ''}`
  // A kit at level agent-ready or agent-ready-complete also has the folder agent/ with the kit's
  // agent/checks.json and agent/guide.md (KHP K17), as the workflow writes it (--agent).
  const kitRepo = path.dirname(kitJson)
  const level = JSON.parse(fs.readFileSync(kitJson, 'utf8')).level ?? 'basic'
  const agentFiles = level.startsWith('agent-ready') ? ['checks.json', 'guide.md'].filter((name) => fs.statSync(path.join(kitRepo, 'agent', name), { throwIfNoEntry: false })?.isFile()) : []
  if (level.startsWith('agent-ready') && !agentFiles.includes('checks.json')) return [`${kitRepo} is at level ${level} but has no agent/checks.json (KHP K17)`]
  // A kit whose kit.json names resources has the list of their files beside it, and its package
  // carries it (kition-base tools/kit-npm-package.mjs, writeHeadless).
  const hasLock = Boolean(fs.statSync(path.join(kitRepo, LOCK_FILE), { throwIfNoEntry: false })?.isFile())
  if (JSON.parse(fs.readFileSync(kitJson, 'utf8')).resources && !hasLock) return [`${kitRepo} has no ${LOCK_FILE}, and its kit.json names resources`]
  const files = fs.readdirSync(dir).sort()
  const expected = ['README.md', 'kit.json', exe, 'package.json', ...(agentFiles.length ? ['agent'] : []), ...(hasLock ? [LOCK_FILE] : [])].sort()
  if (JSON.stringify(files) !== JSON.stringify(expected)) return [`${dir} holds ${files.join(', ')}, not ${expected.join(', ')}`]
  if (agentFiles.length) {
    const held = fs.readdirSync(path.join(dir, 'agent')).sort()
    if (JSON.stringify(held) !== JSON.stringify(agentFiles)) return [`${dir}/agent holds ${held.join(', ')}, not ${agentFiles.join(', ')}`]
  }
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8'))
  const problems = checkPackageJson(manifest, { name: `${scope}/${kit}-${platform}`, version, commit, repository, role: 'headless', platform })
  if (!fs.readFileSync(path.join(dir, 'kit.json')).equals(fs.readFileSync(kitJson))) problems.push(`its kit.json is not ${kitJson}`)
  for (const name of agentFiles) {
    if (!fs.readFileSync(path.join(dir, 'agent', name)).equals(fs.readFileSync(path.join(kitRepo, 'agent', name)))) problems.push(`its agent/${name} is not ${path.join(kitRepo, 'agent', name)}`)
  }
  if (hasLock && !fs.readFileSync(path.join(dir, LOCK_FILE)).equals(fs.readFileSync(path.join(kitRepo, LOCK_FILE)))) problems.push(`its ${LOCK_FILE} is not ${path.join(kitRepo, LOCK_FILE)}`)
  const format = executableFormat(fs.readFileSync(path.join(dir, exe)))
  if (format !== PLATFORM_FORMATS[platform]) problems.push(`${exe} is ${format}, not ${PLATFORM_FORMATS[platform]}`)
  if (!platform.startsWith('win32-') && process.platform !== 'win32' && !(fs.statSync(path.join(dir, exe)).mode & 0o111)) problems.push(`${exe} is not executable`)
  return problems
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const command = args[0]
  if (command === 'find') {
    try {
      const pools = (JSON.parse(fs.readFileSync(flag('--pools', path.join(here, 'kit-ci-pools.json')), 'utf8')).pools ?? []).map((pool) => pool.repo).filter((repo) => /^[\w.-]+\/[\w.-]+$/.test(repo ?? ''))
      const commit = flag('--commit')
      if (!/^[0-9a-f]{40}$/.test(commit)) throw new Error(`--commit ${commit} is not a full commit SHA`)
      const found = await findPrebuilt({ kit: flag('--kit'), commit, ui: flag('--ui'), platforms: JSON.parse(flag('--platforms')), pools })
      if (found) {
        process.stdout.write(`prebuilt_repo=${found.repo}\nprebuilt_run=${found.run}\nprebuilt_matrix=${JSON.stringify(prebuiltMatrix(JSON.parse(flag('--matrix'))))}\n`)
      }
    } catch (error) {
      process.stderr.write(`no runner pool build used: ${error.message}\n`)
    }
  } else if (command === 'ui' || command === 'headless') {
    const common = { kit: flag('--kit'), version: flag('--version'), commit: flag('--commit'), repository: flag('--repository'), scope: flag('--scope') }
    const problems =
      command === 'ui'
        ? checkUi({ ...common, manifest: JSON.parse(fs.readFileSync(flag('--package-json'), 'utf8')) })
        : checkHeadless({ ...common, dir: flag('--dir'), platform: flag('--platform'), kitJson: flag('--kit-json') })
    if (problems.length) {
      for (const problem of problems) process.stderr.write(`${problem}\n`)
      process.exit(1)
    }
    console.log(`${command} package checked: ${common.scope}/${common.kit} ${common.version}, ${common.repository} ${common.commit}`)
  } else {
    process.stderr.write('usage: node scripts/kit-package-prebuilt.mjs find|ui|headless ... (see the head of this file)\n')
    process.exit(2)
  }
}
