// The fonts and other files the kits bring (kition-base docs/standards/kit-resources.md): in no kit's
// package, listed by content in its `resources.lock.json`. Kition ships those every document may
// need (`install: "kit"`) once for all kits, in public/kits/resources/<kind>/<sha256>.<extension>; the
// runtime gets the others when a document needs one (crates/kition-api/src/kit_resources.rs).
import crypto from 'node:crypto'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { firstRegistry, tarballUrl } from './kitNpm.mjs'

/** A kit's list of its files, in its package. */
const LOCK = 'resources.lock.json'
const FOLDER = 'resources'
const FROM = /^(@[a-z0-9][a-z0-9-]*\/resource-[a-z0-9-]+)@(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$/

const nameOf = (file) => `${file.path.split('/')[0]}/${file.sha256}${path.posix.extname(file.path)}`
const holds = (bytes, file) => bytes.length === file.size && crypto.createHash('sha256').update(bytes).digest('hex') === file.sha256
const readIf = (file) => (fs.existsSync(file) ? fs.readFileSync(file) : null)

function readLock(file) {
  const lock = JSON.parse(fs.readFileSync(file, 'utf8'))
  if (lock.format !== 1 || !Array.isArray(lock.files)) throw new Error(`${file} is not a list of format 1`)
  for (const each of lock.files) {
    const parts = typeof each.path === 'string' ? each.path.split('/') : []
    const good = parts.length > 1 && parts.every((part) => /^[A-Za-z0-9_][A-Za-z0-9._-]*$/.test(part)) && /^[0-9a-f]{64}$/.test(each.sha256) && Number.isSafeInteger(each.size) && FROM.test(each.from)
    if (!good) throw new Error(`${file}: a file this Kition does not read: ${JSON.stringify(each)}`)
  }
  return lock.files
}

const packagesIn = (kitsDir) => (fs.existsSync(kitsDir) ? fs.readdirSync(kitsDir).filter((name) => name.endsWith('-ui')).sort() : [])

/** The files the packages in `kitsDir` bring with them, by name: `{ file, kits }`. */
function shippedResources(kitsDir) {
  const found = new Map()
  for (const kit of packagesIn(kitsDir)) {
    const lock = path.join(kitsDir, kit, LOCK)
    for (const file of fs.existsSync(lock) ? readLock(lock) : []) {
      if (file.install !== 'kit') continue
      const known = found.get(nameOf(file)) ?? { file, kits: [] }
      known.kits.push(kit)
      found.set(nameOf(file), known)
    }
  }
  return found
}

/** The bytes of the file the package in `kitDir` lists at `wanted`, from the folder all kits share; null when it is not there. */
function kitResource(kitDir, wanted) {
  const file = readLock(path.join(kitDir, LOCK)).find((each) => each.path === wanted)
  const bytes = file ? readIf(path.join(kitDir, '..', FOLDER, nameOf(file))) : null
  return bytes && holds(bytes, file) ? bytes : null
}

/**
 * What `doc`, a `Document` of the kit in `kitDir`, draws, whole, with the files of its package (its
 * fonts) that the engine names once it draws text, given as the editor gives them (contract E9c): text
 * whose font never came draws nothing. An empty file says the package has none.
 */
export function drawWithResources(Document, doc, kitDir) {
  let pixels = doc.render(0, 0, 1, doc.width, doc.height)
  // A font the engine takes may need another.
  for (let round = 0; round < 8 && typeof doc.packageResources === 'function'; round += 1) {
    const wanted = JSON.parse(doc.packageResources())
    if (!wanted.length) break
    for (const file of wanted) Document.addPackageResource(file, new Uint8Array(kitResource(kitDir, file) ?? []))
    doc.resourcesCame?.()
    pixels = doc.render(0, 0, 1, doc.width, doc.height)
  }
  return pixels
}

/** The packages in `kitsDir` whose kit.json names shared files, and that bring no list of them. */
function unlisted(kitsDir) {
  return packagesIn(kitsDir).filter((kit) => {
    const manifest = readIf(path.join(kitsDir, kit, 'kit.json'))
    const { kit: withKit = [], use = [] } = (manifest && JSON.parse(manifest).resources) || {}
    return withKit.length + use.length > 0 && !fs.existsSync(path.join(kitsDir, kit, LOCK))
  })
}

/**
 * What is wrong with the shared files of the kits in `kitsDir`: a package that names some and has no
 * list of them, and a file of the lists that is missing in `kitsDir/resources` or not the listed one.
 */
export function kitResourceProblems(kitsDir) {
  const problems = unlisted(kitsDir).map((kit) => `${kit} names resources in kit.json and has no ${LOCK}`)
  for (const [name, { file, kits }] of shippedResources(kitsDir)) {
    const bytes = readIf(path.join(kitsDir, FOLDER, name))
    if (!bytes || !holds(bytes, file)) problems.push(`${file.path} of ${kits.join(', ')} is ${bytes ? 'not the listed file' : 'missing'} in ${path.join(kitsDir, FOLDER)}`)
  }
  return problems
}

/** The wanted files of one resource package, from the first registry that serves all of them as listed. */
async function download(list, from, files, fetchImpl) {
  const [, name, version] = FROM.exec(from)
  const { value } = await firstRegistry(list, from, async (registry) => {
    const response = await fetchImpl(tarballUrl(registry, name, version))
    if (!response.ok) throw new Error(`HTTP ${response.status}`)
    const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'kition-resource-'))
    try {
      fs.writeFileSync(path.join(scratch, 'package.tgz'), Buffer.from(await response.arrayBuffer()))
      // By its bare name, in its own folder: GNU tar reads a drive letter in a path as a remote host.
      execFileSync('tar', ['-xzf', 'package.tgz'], { cwd: scratch, stdio: ['ignore', 'ignore', 'inherit'] })
      return files.map((file) => {
        const bytes = readIf(path.join(scratch, 'package', ...file.path.split('/')))
        if (!bytes || !holds(bytes, file)) throw new Error(`it has no ${file.path} as listed`)
        return bytes
      })
    } finally {
      fs.rmSync(scratch, { recursive: true, force: true })
    }
  })
  return value
}

/**
 * Makes `kitsDir/resources` hold exactly the files the packages in `kitsDir` bring with them: from a
 * local build's own `resources/` when it has one, else from npm. Answers the names it brought and
 * those it removed.
 */
export async function installKitResources(kitsDir, list, fetchImpl = globalThis.fetch) {
  const folder = path.join(kitsDir, FOLDER)
  const wanted = shippedResources(kitsDir)
  const brought = []
  const packages = new Map()
  const put = (name, bytes) => {
    fs.mkdirSync(path.join(folder, path.dirname(name)), { recursive: true })
    fs.writeFileSync(path.join(folder, name), bytes)
    brought.push(name)
  }
  for (const [name, { file, kits }] of wanted) {
    const there = readIf(path.join(folder, name))
    if (there && holds(there, file)) continue
    const local = kits.map((kit) => readIf(path.join(kitsDir, kit, FOLDER, name))).find((bytes) => bytes && holds(bytes, file))
    if (local) put(name, local)
    else packages.set(file.from, [...(packages.get(file.from) ?? []), file])
  }
  await Promise.all(
    [...packages].map(async ([from, files]) => {
      const bytes = await download(list, from, files, fetchImpl)
      files.forEach((file, at) => put(nameOf(file), bytes[at]))
    }),
  )
  const kept = fs.existsSync(folder) ? fs.readdirSync(folder, { recursive: true, withFileTypes: true }).filter((entry) => !entry.isDirectory()) : []
  const names = kept.map((entry) => path.relative(folder, path.join(entry.parentPath, entry.name)).split(path.sep).join('/'))
  const removed = names.filter((name) => !wanted.has(name)).sort()
  for (const name of removed) fs.rmSync(path.join(folder, name))
  return { brought: brought.sort(), removed }
}
