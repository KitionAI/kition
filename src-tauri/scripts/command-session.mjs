// An AI app that uses the kition command as it is told to (check-bundled-command.mjs): it starts the
// registered program for a workspace, and works on a file there over its input and output.
import { spawn } from 'node:child_process'
import readline from 'node:readline'

/** How long one answer may take (ms): the first downloads the kit's program. */
const PATIENCE_MS = 180_000

/**
 * Starts `server` ({ command, args }, as the app's settings have it) for `workspace` and runs
 * `work(call)`: `call(tool, args)` answers what the tool did, and throws what it refused.
 */
export async function withCommand({ server, workspace, env }, work) {
  const args = server.args.map((word) => word.replace('${workspaceFolder}', workspace))
  const child = spawn(server.command, args, { cwd: workspace, env, stdio: ['pipe', 'pipe', 'pipe'] })
  const waiting = new Map()
  let complaint = ''
  let ended = null
  const fail = (why) => {
    ended ??= new Error(`the kition command ${why}: ${complaint.trim().slice(-2000)}`)
    for (const { reject } of waiting.values()) reject(ended)
    waiting.clear()
  }
  child.on('error', (error) => fail(`did not start (${error.message})`))
  child.on('close', (code) => fail(`ended with ${code}`))
  child.stdin.on('error', () => {})
  child.stderr.on('data', (chunk) => { complaint += chunk })
  readline.createInterface({ input: child.stdout }).on('line', (line) => {
    const { id, result, error } = JSON.parse(line)
    const asked = waiting.get(id)
    waiting.delete(id)
    if (error) asked?.reject(new Error(JSON.stringify(error)))
    else asked?.resolve(result)
  })
  const say = (message) => child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`)
  let last = 0
  const ask = (method, params) => new Promise((resolve, reject) => {
    if (ended) return reject(ended)
    const id = (last += 1)
    const timer = setTimeout(() => {
      waiting.delete(id)
      reject(new Error(`${method} was not answered in time: ${complaint.trim().slice(-2000)}`))
    }, PATIENCE_MS)
    const done = (settle) => (value) => { clearTimeout(timer); settle(value) }
    waiting.set(id, { resolve: done(resolve), reject: done(reject) })
    say({ id, method, params })
  })
  try {
    await ask('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'check', version: '1' } })
    say({ method: 'notifications/initialized' })
    return await work(async (tool, params) => {
      const { isError, structuredContent, content } = await ask('tools/call', { name: tool, arguments: params })
      if (isError) throw new Error(`${tool}: ${content?.[0]?.text}`)
      return structuredContent
    })
  } finally {
    const gone = ended ? null : new Promise((resolve) => { child.once('close', resolve) })
    child.stdin.end()
    const timer = setTimeout(() => child.kill(), 10_000)
    await gone
    clearTimeout(timer)
  }
}
