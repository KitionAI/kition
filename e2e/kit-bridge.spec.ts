import fs from 'node:fs/promises'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { expect, test } from '@playwright/test'
import { installDesktopHost } from './helpers/desktopHost'
import { serveWorkspace } from './helpers/embeddedKit'
import { fulfillJson, mockLocalWorkspaceApi } from './helpers/mockApi'
import { dismissFirstRunActivation } from './helpers/onboarding'

const SDK_DIR = path.join(process.cwd(), 'public', 'kits', 'cad-ui', 'engine')
const SDK_WASM = path.join(SDK_DIR, 'kition_cad_kit_bg.wasm')

type NodeCadSdk = {
  default: (input: { module_or_path: Buffer }) => Promise<unknown>
  CadDocument: { create(name: string, width: number, height: number): { save(): Uint8Array; execute(command: string, params: string): string; free(): void } }
}

/** A drawing with one closed polyline, made by the engine the page runs. */
async function drawingFixture() {
  const sdk = (await import(pathToFileURL(path.join(SDK_DIR, 'kition_cad_kit.js')).href)) as NodeCadSdk
  await sdk.default({ module_or_path: await fs.readFile(SDK_WASM) })
  const doc = sdk.CadDocument.create('Logo.dxf', 400, 300)
  doc.execute('polyline.add', JSON.stringify({ vertices: [[20, 20], [100, 20], [100, 80], [20, 80]], closed: true }))
  const bytes = doc.save()
  doc.free()
  return Buffer.from(bytes)
}

/** The runtime's bridge requests, one JSON-RPC message per server-sent event, as `bridge.rs` sends them. */
function bridgeEvents(file: string) {
  return events([
    { jsonrpc: '2.0', method: 'bridge.ready', params: { session: 7 } },
    { jsonrpc: '2.0', id: 1, method: 'kit/documents', params: {} },
    { jsonrpc: '2.0', id: 2, method: 'kit/call', params: { path: file, kit: 'kit.cad', tool: 'commands', arguments: { query: 'ellipse' } } },
    { jsonrpc: '2.0', id: 3, method: 'kit/call', params: { path: file, kit: 'kit.cad', tool: 'run', arguments: { steps: [{ command: 'ellipse.add', params: { center: { x: 260, y: 160 }, major: { x: 60, y: 0 }, ratio: 0.5 } }], save: false } } },
    { jsonrpc: '2.0', id: 4, method: 'kit/preview', params: { path: file, maxSize: 200 } },
    { jsonrpc: '2.0', id: 5, method: 'kit/call', params: { path: file, kit: 'kit.cad', tool: 'run', arguments: { steps: [{ command: 'no.such.command' }], save: false } } },
    { jsonrpc: '2.0', id: 6, method: 'kit/call', params: { path: 'other.dxf', kit: 'kit.cad', tool: 'inspect', arguments: {} } },
  ])
}

/** The agent takes its own step back: edit.undo runs as the agent, in the agent's scope. */
function undoEvents(file: string) {
  return events([{ jsonrpc: '2.0', id: 7, method: 'kit/call', params: { path: file, kit: 'kit.cad', tool: 'run', arguments: { steps: [{ command: 'edit.undo' }], save: false } } }])
}

function events(messages: unknown[]) {
  return messages.map((message) => `data: ${JSON.stringify(message)}\n\n`).join('')
}

const UI_MARKER = path.join(process.cwd(), 'public', 'kits', 'cad-ui', 'kit-ui.json')

// The bridge to the kit's own editor (KitFrame).
test('the agent edits a drawing open in the page through the Kit AI bridge', async ({ page, baseURL }) => {
  test.skip(!existsSync(SDK_WASM) || !existsSync(UI_MARKER), 'the CAD kit is not built into public/kits/cad-ui')
  test.setTimeout(90_000)
  const host = await installDesktopHost(page)
  try {
    await fs.writeFile(path.join(host.root, 'Logo.dxf'), await drawingFixture())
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
      if (streams === 1) return route.fulfill({ ...stream, body: bridgeEvents('Logo.dxf') })
      if (streams === 2) {
        await undoReleased
        return route.fulfill({ ...stream, body: undoEvents('Logo.dxf') })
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
    const marks = { unsaved: 'cad-unsaved', agent: 'cad-agent-edited' }
    await expect(view.getByTestId('cad-status')).toContainText('objects', { timeout: 30_000 })

    const answer = async (id: number) => {
      await expect.poll(() => posted.find((entry) => entry.message.id === id), { timeout: 30_000 }).toBeTruthy()
      return posted.find((entry) => entry.message.id === id)!
    }
    const documents = await answer(1)
    expect(documents.session).toBe('7')
    expect(documents.message.result).toEqual({ documents: [{ path: 'Logo.dxf', kit: 'kit.cad', dirty: false, revision: expect.any(Number), capabilities: expect.any(Array) }] })

    const commands = (await answer(2)).message.result as { commands: Array<{ id: string; description: string | null }>; total: number }
    expect(commands.commands.map((command) => command.id)).toContain('ellipse.add')
    // AX14: the description says what the command does in a sentence, not a title or a parameter dump.
    const ellipse = commands.commands.find((command) => command.id === 'ellipse.add')?.description ?? ''
    expect(ellipse).toMatch(/^[A-Z].{20,}/)
    expect(ellipse.trim().split(/\s+/).length).toBeGreaterThanOrEqual(4)
    expect(ellipse).not.toContain('Params:')
    expect(ellipse.toLowerCase()).toContain('ellipse')

    // The edit runs in the open editor: it shows at once, unsaved, marked as the agent's.
    const run = (await answer(3)).message.result as { completed: Array<{ command: string; changed: boolean }>; saved: boolean; document: { dirty: boolean; canUndo: boolean } }
    expect(run.completed).toEqual([{ command: 'ellipse.add', changed: true, result: expect.anything() }])
    expect(run.saved).toBe(false)
    // The step is the agent's (KitAgent A7, KitModel 1.1 M12a): the person's history, which
    // `canUndo` reports, has nothing of theirs to undo.
    expect(run.document).toMatchObject({ dirty: true, canUndo: false })
    await expect(view.getByTestId('cad-status')).toContainText('2 objects')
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
    await expect(view.getByTestId('cad-status')).toContainText('1 objects')
    // The kit opens in Menus (its kit.json `ui.display`): the person's Undo is Edit ▸ Undo.
    await view.getByTestId('ribbon-tab-Edit').click()
    await expect(view.getByTestId('cad-cmd-edit.undo')).toBeDisabled()
  } finally {
    await host.dispose()
  }
})
