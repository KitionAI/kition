import fs from 'node:fs/promises'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { expect, test } from '@playwright/test'
import { installDesktopHost } from './helpers/desktopHost'
import { serveWorkspace } from './helpers/embeddedKit'
import { fulfillJson, mockLocalWorkspaceApi } from './helpers/mockApi'
import { dismissFirstRunActivation } from './helpers/onboarding'

const SDK_DIR = path.join(process.cwd(), 'public', 'kits', 'vector-ui', 'engine')
const SDK_WASM = path.join(SDK_DIR, 'kition_vector_kit_bg.wasm')

type NodeVectorSdk = {
  default: (input: { module_or_path: Buffer }) => Promise<unknown>
  VectorDocument: { create(name: string, width: number, height: number): { save(): Uint8Array; execute(command: string, params: string): string; free(): void } }
}

/** A 400 x 300 pt drawing with one rectangle, made by the engine the page runs. */
async function drawingFixture() {
  const sdk = (await import(pathToFileURL(path.join(SDK_DIR, 'kition_vector_kit.js')).href)) as NodeVectorSdk
  await sdk.default({ module_or_path: await fs.readFile(SDK_WASM) })
  const doc = sdk.VectorDocument.create('Logo.kvector', 400, 300)
  doc.execute('shape.rectangle', JSON.stringify({ x: 20, y: 20, width: 80, height: 60 }))
  const bytes = doc.save()
  doc.free()
  return Buffer.from(bytes)
}

/** The runtime's bridge requests, one JSON-RPC message per server-sent event, as `bridge.rs` sends them. */
function bridgeEvents(file: string) {
  return events([
    { jsonrpc: '2.0', method: 'bridge.ready', params: { session: 7 } },
    { jsonrpc: '2.0', id: 1, method: 'kit/documents', params: {} },
    { jsonrpc: '2.0', id: 2, method: 'kit/call', params: { path: file, kit: 'kit.vector', tool: 'commands', arguments: { query: 'ellipse' } } },
    { jsonrpc: '2.0', id: 3, method: 'kit/call', params: { path: file, kit: 'kit.vector', tool: 'run', arguments: { steps: [{ command: 'shape.ellipse', params: { frame: { x: 200, y: 100, width: 120, height: 120 } } }], save: false } } },
    { jsonrpc: '2.0', id: 4, method: 'kit/preview', params: { path: file, maxSize: 200 } },
    { jsonrpc: '2.0', id: 5, method: 'kit/call', params: { path: file, kit: 'kit.vector', tool: 'run', arguments: { steps: [{ command: 'no.such.command' }], save: false } } },
    { jsonrpc: '2.0', id: 6, method: 'kit/call', params: { path: 'other.kvector', kit: 'kit.vector', tool: 'inspect', arguments: {} } },
  ])
}

/** The agent takes its own step back: edit.undo runs as the agent, in the agent's scope. */
function undoEvents(file: string) {
  return events([{ jsonrpc: '2.0', id: 7, method: 'kit/call', params: { path: file, kit: 'kit.vector', tool: 'run', arguments: { steps: [{ command: 'edit.undo' }], save: false } } }])
}

function events(messages: unknown[]) {
  return messages.map((message) => `data: ${JSON.stringify(message)}\n\n`).join('')
}

const UI_MARKER = path.join(process.cwd(), 'public', 'kits', 'vector-ui', 'kit-ui.json')

// The bridge to the kit's own editor (KitFrame).
test('the agent edits a drawing open in the page through the Kit AI bridge', async ({ page, baseURL }) => {
  test.skip(!existsSync(SDK_WASM) || !existsSync(UI_MARKER), 'the Vector kit is not built into public/kits/vector-ui')
  test.setTimeout(90_000)
  const host = await installDesktopHost(page)
  try {
    await fs.writeFile(path.join(host.root, 'Logo.kvector'), await drawingFixture())
    await mockLocalWorkspaceApi(page)
    await serveWorkspace(page, host.root)
    let streams = 0
    let releaseUndo = () => {}
    const undoReleased = new Promise<void>((resolve) => (releaseUndo = resolve))
    const stream = { status: 200, headers: { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' } }
    await page.route('**/v1/kits/bridge', async (route) => {
      if (route.request().method() !== 'GET') return route.fallback()
      streams += 1
      // The first stream carries the requests; the first reconnect carries the agent's undo once the
      // test has looked at the edit; later reconnects are told there is nothing more.
      if (streams === 1) return route.fulfill({ ...stream, body: bridgeEvents('Logo.kvector') })
      if (streams === 2) {
        await undoReleased
        return route.fulfill({ ...stream, body: undoEvents('Logo.kvector') })
      }
      await route.fulfill({ status: 204, body: '' })
    })
    const posted: Array<{ session: string | null; message: Record<string, unknown> }> = []
    await page.route('**/v1/kits/bridge?**', async (route) => {
      const url = new URL(route.request().url())
      posted.push({ session: url.searchParams.get('session'), message: route.request().postDataJSON() as Record<string, unknown> })
      await fulfillJson(route, { code: 200, message: 'success', data: {} })
    })

    await page.goto(new URL('/documents', baseURL!).toString(), { waitUntil: 'domcontentloaded' })
    await dismissFirstRunActivation(page)
    await page.locator('.document-tree-row', { hasText: 'Logo' }).first().click()
    // The editor offers the open drawing to the bridge as soon as it has opened it.
    const view = page.frameLocator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]')
    const marks = { unsaved: 'vector-unsaved', agent: 'vector-agent-edited' }
    await expect(view.getByTestId('vector-status')).toContainText('objects', { timeout: 30_000 })

    const answer = async (id: number) => {
      await expect.poll(() => posted.find((entry) => entry.message.id === id), { timeout: 30_000 }).toBeTruthy()
      return posted.find((entry) => entry.message.id === id)!
    }
    const documents = await answer(1)
    expect(documents.session).toBe('7')
    expect(documents.message.result).toEqual({ documents: [{ path: 'Logo.kvector', kit: 'kit.vector', dirty: false, revision: expect.any(Number), capabilities: expect.any(Array) }] })

    const commands = (await answer(2)).message.result as { commands: Array<{ id: string; description: string | null }>; total: number }
    expect(commands.commands.map((command) => command.id)).toContain('shape.ellipse')
    // AX14: the description says what the command does in a sentence, not a title or a parameter dump.
    const ellipse = commands.commands.find((command) => command.id === 'shape.ellipse')?.description ?? ''
    expect(ellipse).toMatch(/^[A-Z].{20,}/)
    expect(ellipse.trim().split(/\s+/).length).toBeGreaterThanOrEqual(4)
    expect(ellipse).not.toContain('Params:')
    expect(ellipse.toLowerCase()).toContain('ellipse')

    // The edit runs in the open editor: it shows at once, unsaved, marked as the agent's.
    const run = (await answer(3)).message.result as { completed: Array<{ command: string; changed: boolean }>; saved: boolean; document: { dirty: boolean; canUndo: boolean } }
    expect(run.completed).toEqual([{ command: 'shape.ellipse', changed: true, result: expect.anything() }])
    expect(run.saved).toBe(false)
    // The step is the agent's (KitAgent A7, KitModel 1.1 M12a): the person's history, which
    // `canUndo` reports, has nothing of theirs to undo.
    expect(run.document).toMatchObject({ dirty: true, canUndo: false })
    await expect(view.getByTestId('vector-status')).toContainText('2 objects')
    await expect(view.getByTestId(marks.unsaved)).toBeVisible()
    await expect(view.getByTestId(marks.agent)).toBeVisible()
    await expect.poll(() => posted.some((entry) => entry.message.method === 'kit.changed' && (entry.message.params as { by: string }).by === 'agent')).toBe(true)

    const preview = (await answer(4)).message.result as { png: string }
    expect(Buffer.from(preview.png, 'base64').subarray(1, 4).toString()).toBe('PNG')

    // Failures are errors the agent can read, never silent.
    expect((await answer(5)).message.error).toMatchObject({ message: expect.stringContaining('no.such.command') })
    expect((await answer(6)).message.error).toMatchObject({ message: expect.stringContaining('not open in a kit editor') })

    // The agent's undo takes back only its own step (A7, M12a); the person's Undo keeps it, so
    // theirs stays off.
    releaseUndo()
    const undone = (await answer(7)).message.result as { completed: Array<{ command: string; changed: boolean }>; document: { canUndo: boolean } }
    expect(undone.completed).toEqual([{ command: 'edit.undo', changed: true, result: expect.anything() }])
    expect(undone.document.canUndo).toBe(false)
    await expect(view.getByTestId('vector-status')).toContainText('1 objects')
    // The kit opens in Menus (its kit.json `ui.display`): the person's Undo is Edit ▸ Undo.
    await view.getByTestId('vector-menu-Edit').click()
    await expect(view.getByTestId('vector-cmd-edit.undo')).toBeDisabled()
  } finally {
    await host.dispose()
  }
})
