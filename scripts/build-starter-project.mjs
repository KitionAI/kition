#!/usr/bin/env node
// Builds the scripted examples in public/onboarding/project/ from
// scripts/starter-project/<name>.yaml, offline, with the editor engines Kition Desktop pins
// (kits/kits.lock.json). Fetch them first: node scripts/fetch-kits.mjs
//
//   node scripts/build-starter-project.mjs                 build the scripted examples
//   node scripts/build-starter-project.mjs board table     build the sources whose name starts with these
//   ... --out <dir>                                        write the files into <dir> instead of public/onboarding/project
//
// A source file:
//
//   kit: board                          # the kit, as kits/modules.json names it
//   file: Product roadmap.kboard        # the file's name in the sample project
//   size: { width: 1920, height: 1080 } # what the kit creates the document with
//   steps:                              # the editor's commands, in order
//     - { command: element.add, params: { ... }, as: root }
//     - { command: mindmap.addChild, params: { node: $root.created.0, text: Menu } }
//
// A string parameter that starts with `$` reads an earlier step's result: `$root.created.0` is
// `created[0]` of the result of the step saved `as: root`. `$$` is a literal `$`.
//
// A command or parameter the pinned editors no longer have fails the build. CI builds all of them.
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import YAML from 'yaml'
import { drawWithResources } from './lib/kitResources.mjs'

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const sourceDir = path.join(repoRoot, 'scripts', 'starter-project')

/** `value` with every `$name.path` replaced by that part of a saved result. */
function resolve(value, results) {
  if (typeof value === 'string') {
    if (value.startsWith('$$')) return value.slice(1)
    if (!value.startsWith('$')) return value
    const [name, ...keys] = value.slice(1).split('.')
    if (!(name in results)) throw new Error(`${value}: no step was saved as ${name}`)
    let at = results[name]
    for (const key of keys) {
      const next = at == null ? undefined : at[Array.isArray(at) && /^\d+$/.test(key) ? Number(key) : key]
      if (next === undefined) throw new Error(`${value}: the result of ${name} has no ${key}: ${JSON.stringify(at).slice(0, 400)}`)
      at = next
    }
    return at
  }
  if (Array.isArray(value)) return value.map((item) => resolve(item, results))
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, resolve(item, results)]))
  return value
}

function loadSources(filters) {
  return fs.readdirSync(sourceDir)
    .filter((name) => name.endsWith('.yaml'))
    .sort()
    .map((name) => ({ name: name.replace(/\.yaml$/, ''), ...YAML.parse(fs.readFileSync(path.join(sourceDir, name), 'utf8')) }))
    .filter((source) => !filters.length || filters.some((filter) => source.name.startsWith(filter)))
}

/** Builds one example and opens it again before it is written: a broken one cannot replace one that works. */
async function build(source, out) {
  const modules = JSON.parse(fs.readFileSync(path.join(repoRoot, 'kits', 'modules.json'), 'utf8'))
  const spec = modules[source.kit]
  const dir = path.join(repoRoot, 'public', 'kits', `${source.kit}-ui`)
  const module = path.join(dir, 'engine', spec.module)
  if (!fs.existsSync(`${module}.js`)) throw new Error(`the ${source.kit} editor is not there; fetch it first: node scripts/fetch-kits.mjs`)
  const sdk = await import(pathToFileURL(`${module}.js`).href)
  await sdk.default({ module_or_path: fs.readFileSync(`${module}_bg.wasm`) })
  const Document = sdk[spec.class]
  const doc = Document.create(source.file, source.size.width, source.size.height)
  const results = {}
  try {
    for (const [index, step] of source.steps.entries()) {
      try {
        const answer = doc.execute(step.command, JSON.stringify(resolve(step.params ?? {}, results)))
        if (step.as) results[step.as] = JSON.parse(answer)
        // The next step measures text in the fonts this one brought.
        drawWithResources(Document, doc, dir)
      } catch (error) {
        throw new Error(`step ${index + 1} (${step.command}): ${error?.message ?? error}`, { cause: error })
      }
    }
    const bytes = doc.save(source.file)
    const reopened = Document.open(source.file, bytes)
    try {
      const errors = JSON.parse(reopened.check()).diagnostics.filter((item) => item.severity === 'error')
      if (errors.length) throw new Error(JSON.stringify(errors))
    } finally {
      reopened.free()
    }
    fs.mkdirSync(out, { recursive: true })
    fs.writeFileSync(path.join(out, source.file), bytes)
    console.log(`${source.name}: ${source.file}, ${bytes.length} bytes`)
  } finally {
    doc.free()
  }
}

const args = process.argv.slice(2)
const outAt = args.indexOf('--out')
if (outAt >= 0 && (!args[outAt + 1] || args[outAt + 1].startsWith('--'))) throw new Error('--out takes a folder')
const out = outAt < 0 ? path.join(repoRoot, 'public', 'onboarding', 'project') : path.resolve(args[outAt + 1])
const filters = args.filter((_, index) => outAt < 0 || (index !== outAt && index !== outAt + 1))
const unknown = filters.find((arg) => arg.startsWith('--'))
if (unknown) throw new Error(`unknown option ${unknown}`)
const sources = loadSources(filters)
if (!sources.length) throw new Error(`no source in scripts/starter-project matches ${filters.join(', ')}`)
for (const source of sources) {
  try {
    await build(source, out)
  } catch (error) {
    console.error(`${source.name}: ${error.message}`)
    process.exitCode = 1
  }
}
