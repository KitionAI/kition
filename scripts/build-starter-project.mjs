#!/usr/bin/env node
// Builds the scripted examples in public/onboarding/project/ from
// scripts/starter-project/<name>.yaml, with the released kits that Kition Desktop pins
// (kits/kits.lock.json). Use --local to run the commands with the bundled editor engines.
//
//   node scripts/build-starter-project.mjs                 build the scripted examples
//   node scripts/build-starter-project.mjs board table     build the sources whose name starts with these
//   ... --out <dir>                                        write the files into <dir> instead of public/onboarding/project
//   ... --previews <dir>                                   also write each file's rendered preview as <name>.png
//   ... --local                                            run the recipes offline in the installed editor engines
//   ... --keep                                             keep the temporary workspace and print its path
//
// A source file:
//
//   kit: board                          # the kit's tool prefix (`board_create`, `board_run`, ...)
//   file: Product roadmap.kboard         # the file's name in the sample project
//   size: { width: 1920, height: 1080 } # optional, for `<kit>_create`
//   fonts: [Inter-Variable.ttf]         # optional font files under the editor package’s fonts/ directory
//   content: |                          # either the file's text, written as it is (Markdown, HTML) ...
//   steps:                              # ... or the kit's commands, in order
//     - { command: element.add, params: { ... }, as: root, on: [...], at: { ... } }
//     - { command: mindmap.addChild, params: { node: $root.created.0, text: Menu } }
//   preview: { target: ..., view: ... } # optional arguments for the preview's `<kit>_inspect`
//
// A string parameter that starts with `$` reads an earlier step's result: `$root.created.0` is
// `created[0]` of the result of the step saved `as: root`. `$$` is a literal `$`.
//
// The kits come from npm through `npx @kition/cli` (KITION_CLI names another `kition`), installed
// at the pinned versions into KITION_HOME (default: a folder in the system's temporary folder).
import { execFileSync, spawn } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import YAML from 'yaml'

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const sourceDir = path.join(repoRoot, 'scripts', 'starter-project')
const CLI_VERSION = '0.1.1'

function cli() {
  if (process.env.KITION_CLI) return { command: process.env.KITION_CLI, args: [] }
  return { command: 'npx', args: ['-y', `@kition/cli@${CLI_VERSION}`] }
}

/** A JSON-RPC client on the stdio of `kition mcp`. */
function connect(workspace, env) {
  const { command, args } = cli()
  const child = spawn(command, [...args, 'mcp', '--workspace', workspace], { stdio: ['pipe', 'pipe', 'pipe'], env })
  let buffer = ''
  let stderr = ''
  let nextId = 1
  const pending = new Map()
  child.stderr.on('data', (chunk) => { stderr = (stderr + chunk).slice(-4000) })
  child.stdout.on('data', (chunk) => {
    buffer += chunk
    for (let at = buffer.indexOf('\n'); at >= 0; at = buffer.indexOf('\n')) {
      const line = buffer.slice(0, at).trim()
      buffer = buffer.slice(at + 1)
      if (!line.startsWith('{')) continue
      const message = JSON.parse(line)
      const waiter = pending.get(message.id)
      if (!waiter) continue
      pending.delete(message.id)
      if (message.error) waiter.reject(new Error(JSON.stringify(message.error)))
      else waiter.resolve(message.result)
    }
  })
  child.on('close', (code) => {
    for (const waiter of pending.values()) waiter.reject(new Error(`kition mcp exited (${code}): ${stderr}`))
  })
  const request = (method, params) => new Promise((resolve, reject) => {
    const id = nextId++
    pending.set(id, { resolve, reject })
    child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`)
  })
  return {
    async start() {
      await request('initialize', { protocolVersion: '2025-03-26', capabilities: {}, clientInfo: { name: 'build-starter-project', version: '1' } })
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized', params: {} })}\n`)
    },
    /** Calls a tool; throws with the tool's own words when it answers an error. */
    async call(name, args) {
      const result = await request('tools/call', { name, arguments: args })
      if (result.isError) {
        const text = (result.content ?? []).filter((part) => part.type === 'text').map((part) => part.text).join('\n')
        throw new Error(`${name}: ${text.slice(0, 3000)}`)
      }
      return result
    },
    close: () => child.kill(),
  }
}

/** The names of the saved results that `value` reads (`$name.path`). */
function refsIn(value, found = new Set()) {
  if (typeof value === 'string') {
    if (value.startsWith('$') && !value.startsWith('$$')) found.add(value.slice(1).split('.')[0])
  } else if (Array.isArray(value)) {
    for (const item of value) refsIn(item, found)
  } else if (value && typeof value === 'object') {
    for (const item of Object.values(value)) refsIn(item, found)
  }
  return found
}

/** `value` with every `$name.path` replaced by that part of a saved result. */
export function resolve(value, results) {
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

/** Runs the source's steps: as few `<kit>_run` calls as the references between steps allow. */
async function runSteps(mcp, source, file) {
  const results = {}
  let batch = []
  let done = 0
  async function flush() {
    if (!batch.length) return
    const steps = batch.map(({ step }) => {
      const sent = { command: step.command }
      for (const key of ['params', 'on', 'at']) if (step[key] !== undefined) sent[key] = resolve(step[key], results)
      return sent
    })
    let answer
    try {
      answer = await mcp.call(`${source.kit}_run`, { path: file, steps, check: false, changes: false })
    } catch (error) {
      throw new Error(`steps ${done + 1}-${done + batch.length} (${batch.map(({ step }) => step.command).join(', ')}): ${error.message}`)
    }
    const completed = answer.structuredContent?.completed ?? []
    batch.forEach(({ step }, index) => {
      if (step.as) results[step.as] = completed[index]?.result ?? null
    })
    done += batch.length
    batch = []
  }
  for (const step of source.steps ?? []) {
    const names = refsIn([step.params, step.on, step.at])
    if ([...names].some((name) => !(name in results))) await flush()
    batch.push({ step })
    if (batch.length >= 40) await flush()
  }
  await flush()
  return done
}

async function buildOne(mcp, workspace, source, out, previews) {
  const file = source.file
  const target = path.join(workspace, file)
  if (source.content !== undefined) {
    fs.writeFileSync(target, source.content)
  } else {
    await mcp.call(`${source.kit}_create`, { path: file, ...(source.size ? { size: source.size } : {}) })
  }
  const steps = await runSteps(mcp, source, file)
  const check = await mcp.call(`${source.kit}_check`, { path: file }).catch((error) => ({ structuredContent: { diagnostics: [{ severity: 'error', message: error.message }] } }))
  const diagnostics = check.structuredContent?.diagnostics ?? []
  const inspect = await mcp.call(`${source.kit}_inspect`, { path: file, preview: true, ...(source.preview ?? {}) })
  const image = (inspect.content ?? []).find((part) => part.type === 'image')
  if (previews && image) {
    fs.mkdirSync(previews, { recursive: true })
    fs.writeFileSync(path.join(previews, `${source.name}.png`), Buffer.from(image.data, 'base64'))
  }
  fs.mkdirSync(out, { recursive: true })
  fs.copyFileSync(target, path.join(out, file))
  const size = fs.statSync(target).size
  console.log(`${source.name}: ${file} (${source.kit}, ${steps} steps, ${(size / 1024).toFixed(1)} KB)${image ? '' : ' no preview'}`)
  for (const diagnostic of diagnostics) console.log(`  ${diagnostic.severity ?? 'note'} ${diagnostic.code ?? ''} ${diagnostic.message ?? ''}`.trimEnd())
  return { name: source.name, file, kit: source.kit, size, errors: diagnostics.filter((diagnostic) => diagnostic.severity === 'error').length }
}

export function loadSources(filters = []) {
  return fs.readdirSync(sourceDir)
    .filter((name) => name.endsWith('.yaml'))
    .sort()
    .map((name) => ({ name: name.replace(/\.yaml$/, ''), ...YAML.parse(fs.readFileSync(path.join(sourceDir, name), 'utf8')) }))
    .filter((source) => !filters.length || filters.some((filter) => source.name.startsWith(filter)))
}

function installKits(sources, env) {
  const lock = JSON.parse(fs.readFileSync(path.join(repoRoot, 'kits', 'kits.lock.json'), 'utf8'))
  const { command, args } = cli()
  const wanted = [...new Set(sources.map((source) => source.kit))].filter((kit) => {
    if (!lock[kit]) throw new Error(`kits/kits.lock.json pins no kit ${kit}`)
    return !fs.existsSync(path.join(env.KITION_HOME, 'kits', kit, lock[kit].version))
  })
  if (wanted.length) execFileSync(command, [...args, 'kit', 'install', ...wanted.map((kit) => `${kit}@${lock[kit].version}`)], { env, stdio: 'inherit' })
}

// The local recipes use the same editor commands and result references as the YAML sources.
// Reopen the bytes before writing them so a broken package cannot replace a working example.
async function buildLocal(source, out) {
  const modules = JSON.parse(fs.readFileSync(path.join(repoRoot, 'kits/modules.json'), 'utf8'))
  const spec = modules[source.kit]
  const dir = path.join(repoRoot, 'public/kits', source.kit + '-ui')
  const module = path.join(dir, 'engine', spec.module)
  const sdk = await import(pathToFileURL(module + '.js').href)
  await sdk.default({ module_or_path: fs.readFileSync(module + '_bg.wasm') })
  for (const font of source.fonts ?? []) sdk.addFont(fs.readFileSync(path.join(dir, 'fonts', font)))
  const Document = sdk[spec.class]
  const doc = Document.create(source.file, source.size.width, source.size.height)
  const results = {}
  try {
    for (const step of source.steps) {
      if (step.on || step.at) throw new Error('Use MCP for steps with targets or scopes')
      const response = doc.execute(step.command, JSON.stringify(resolve(step.params ?? {}, results)))
      if (step.as) results[step.as] = JSON.parse(response)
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
    console.log(source.file, bytes.length)
  } finally {
    doc.free()
  }
}

async function main() {
  const args = process.argv.slice(2)
  const option = (flag) => {
    const at = args.indexOf(flag)
    return at < 0 ? undefined : path.resolve(args[at + 1])
  }
  const out = option('--out') ?? path.join(repoRoot, 'public', 'onboarding', 'project')
  const previews = option('--previews')
  const filters = args.filter((arg, index) => !arg.startsWith('--') && !['--out', '--previews'].includes(args[index - 1]))
  const sources = loadSources(filters)
  if (!sources.length) throw new Error(`no source in scripts/starter-project matches ${filters.join(', ')}`)

  if (args.includes('--local')) {
    if (previews || args.includes('--keep')) throw new Error('--previews and --keep require MCP')
    for (const source of sources) await buildLocal(source, out)
    return
  }

  const env = { ...process.env, KITION_HOME: process.env.KITION_HOME ?? path.join(os.tmpdir(), 'kition-starter-project-home') }
  installKits(sources, env)
  const workspace = fs.mkdtempSync(path.join(os.tmpdir(), 'kition-starter-project-'))
  const mcp = connect(workspace, env)
  let failed = 0
  try {
    await mcp.start()
    for (const source of sources) {
      try {
        const built = await buildOne(mcp, workspace, source, out, previews)
        if (built.errors) failed += 1
      } catch (error) {
        failed += 1
        console.error(`${source.name}: FAILED ${error.message}`)
      }
    }
  } finally {
    mcp.close()
    if (args.includes('--keep')) console.log(`workspace kept: ${workspace}`)
    else fs.rmSync(workspace, { recursive: true, force: true })
  }
  if (failed) process.exit(1)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error.message)
    process.exit(1)
  })
}
