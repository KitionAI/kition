import fs from 'node:fs/promises'
import { existsSync } from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { expect, test, type Page } from '@playwright/test'
import { installDesktopHost } from './helpers/desktopHost'
import { serveWorkspace } from './helpers/embeddedKit'
import { mockLocalWorkspaceApi } from './helpers/mockApi'
import { dismissFirstRunActivation } from './helpers/onboarding'

/**
 * Kition serves a kit's checkpoints and view state (Kit UI protocol sections 7m and 7n) through the desktop shell's
 * document store and app data; each checkpoint keeps the snapshot of the write that recorded it. The test speaks for the kit at
 * the host-call level: over the host channel the open CAD editor was handed, as a kit editor does. The shell is the
 * Playwright stand-in (`helpers/desktopHost.ts`); the store's own rules are tested in `src-tauri` (cases
 * kition.kits.checkpoints/store-rules and view-state-outside-workspace).
 */

const SDK_DIR = path.join(process.cwd(), 'public', 'kits', 'cad-ui', 'engine')
const SDK_WASM = path.join(SDK_DIR, 'kition_cad_kit_bg.wasm')
const UI_MARKER = path.join(process.cwd(), 'public', 'kits', 'cad-ui', 'kit-ui.json')

type NodeCadSdk = {
  default: (input: { module_or_path: Buffer }) => Promise<unknown>
  CadDocument: { create(name: string, width: number, height: number): { save(): Uint8Array; execute(command: string, params: string): string; free(): void } }
}

async function drawingFixture() {
  const sdk = (await import(pathToFileURL(path.join(SDK_DIR, 'kition_cad_kit.js')).href)) as NodeCadSdk
  await sdk.default({ module_or_path: await fs.readFile(SDK_WASM) })
  const doc = sdk.CadDocument.create('Logo.dxf', 400, 300)
  doc.execute('polyline.add', JSON.stringify({ vertices: [[20, 20], [100, 20], [100, 80], [20, 80]], closed: true }))
  const bytes = doc.save()
  doc.free()
  return Buffer.from(bytes)
}

type Answer = { result?: Record<string, unknown>; error?: { code: number; message?: string; data?: { reason?: string } } }

/** Sends `method` from inside the kit's frame over the host channel it received with the handshake. */
async function fromKit(page: Page, method: string, params: Record<string, unknown>, bytes: Record<string, number[]> = {}): Promise<Answer> {
  const frame = page.frames().find((candidate) => candidate.url().includes('/kits/cad-ui/'))
  if (!frame) throw new Error('the CAD kit frame is not open')
  return frame.evaluate(async ({ method, params, bytes }) => {
    const port = (window as unknown as { __e2eKitPort?: MessagePort }).__e2eKitPort
    if (!port) throw new Error('the kit has no host channel')
    const id = `e2e-${method}-${Math.random()}`
    const buffers = Object.fromEntries(Object.entries(bytes).map(([key, values]) => [key, new Uint8Array(values).buffer]))
    return new Promise<Answer>((resolve) => {
      const answer = (event: MessageEvent) => {
        if (event.data?.id !== id) return
        port.removeEventListener('message', answer)
        // ArrayBuffers come back as their lengths.
        const result = event.data.result as Record<string, unknown> | undefined
        const plain = result && Object.fromEntries(Object.entries(result).map(([key, value]) => [key, value instanceof ArrayBuffer ? { byteLength: value.byteLength } : value]))
        resolve({ ...(plain ? { result: plain } : {}), ...(event.data.error ? { error: event.data.error } : {}) })
      }
      port.addEventListener('message', answer)
      port.postMessage({ jsonrpc: '2.0', id, method, params: { ...params, ...buffers } })
    })
  }, { method, params, bytes })
}

test('a kit records, lists, renames, reads and deletes its checkpoints, and keeps view state outside the workspace', async ({ page, baseURL }) => {
  test.skip(!existsSync(SDK_WASM) || !existsSync(UI_MARKER), 'the CAD kit is not built into public/kits/cad-ui')
  test.setTimeout(90_000)
  const host = await installDesktopHost(page)
  try {
    await fs.writeFile(path.join(host.root, 'Logo.dxf'), await drawingFixture())
    await mockLocalWorkspaceApi(page)
    await serveWorkspace(page, host.root)
    // Every frame keeps the host channel it is handed, so the test can speak for the kit.
    await page.addInitScript(() => {
      window.addEventListener('message', (event) => {
        if ((event.data as { kitionKitUi?: number } | null)?.kitionKitUi === 1 && event.ports[0]) (window as unknown as { __e2eKitPort?: MessagePort }).__e2eKitPort = event.ports[0]
      })
    })
    await page.goto(new URL('/documents', baseURL!).toString(), { waitUntil: 'domcontentloaded' })
    await dismissFirstRunActivation(page)
    await page.locator('.document-tree-row', { hasText: 'Logo' }).first().click()
    const view = page.frameLocator('[data-testid="kit-frame"][data-active="true"] [data-testid="kit-frame-window"]')
    await expect(view.getByTestId('cad-status')).toContainText('objects', { timeout: 30_000 })

    // A KDM state write asks for a labelled checkpoint and is answered with it, the kit's own.
    const written = await fromKit(page, 'host/kdmStateWrite', { path: 'Logo.dxf', fileStamp: 'e2e', checkpoint: { label: 'Draft', description: 'For review' } }, { snapshot: [1, 2, 3], blobs: [], version: [5, 6] })
    expect(written.error).toBeUndefined()
    const checkpoint = written.result?.checkpoint as { id: string; origin: string; label: string; description: string }
    expect(checkpoint).toMatchObject({ origin: 'kit', label: 'Draft', description: 'For review' })
    expect(checkpoint).not.toHaveProperty('available')
    // At exactly the version the write carries (UI-R6), in base64.
    expect(written.result?.checkpoint).toMatchObject({ version: Buffer.from([5, 6]).toString('base64') })
    expect(host.calls.some((call) => call.command === 'write_document_store' && (call.args.request as { checkpoint?: { origin?: string } })?.checkpoint?.origin === 'kit')).toBe(true)
    // A write without the version its snapshot holds is refused, and stores nothing (UI-R6).
    expect((await fromKit(page, 'host/kdmStateWrite', { path: 'Logo.dxf', fileStamp: 'e2e' }, { snapshot: [9], blobs: [] })).error).toMatchObject({ code: -32602 })
    // A later write replaces the stored snapshot; the checkpoint keeps its own.
    expect((await fromKit(page, 'host/kdmStateWrite', { path: 'Logo.dxf', fileStamp: 'e2e-2' }, { snapshot: [4, 4, 4, 4], blobs: [], version: [7] })).error).toBeUndefined()

    // Listed (labelled ones, newest first), renamed, read, deleted.
    const listed = await fromKit(page, 'host/checkpointList', { path: 'Logo.dxf', labelled: true })
    expect(listed.result).toMatchObject({ checkpoints: [{ id: checkpoint.id, label: 'Draft' }], more: false })
    const renamed = await fromKit(page, 'host/checkpointUpdate', { path: 'Logo.dxf', id: checkpoint.id, label: 'Final', description: '' })
    expect(renamed.result?.checkpoint).toMatchObject({ id: checkpoint.id, label: 'Final' })
    expect(renamed.result?.checkpoint).not.toHaveProperty('description')
    const read = await fromKit(page, 'host/checkpointRead', { path: 'Logo.dxf', id: checkpoint.id })
    expect(read.error).toBeUndefined()
    expect(read.result).toMatchObject({ checkpoint: { id: checkpoint.id }, snapshot: { byteLength: 3 }, blobs: { byteLength: 0 } })
    expect((await fromKit(page, 'host/checkpointUpdate', { path: 'Logo.dxf', id: 'none', label: 'x' })).error).toMatchObject({ code: -32000, data: { reason: 'not-found' } })
    expect((await fromKit(page, 'host/checkpointList', { path: 'Logo.dxf', before: 'none' })).error).toMatchObject({ code: -32000, data: { reason: 'not-found' } })
    expect((await fromKit(page, 'host/checkpointUpdate', { path: 'Logo.dxf', id: checkpoint.id, label: 'x'.repeat(201) })).error).toMatchObject({ data: { reason: 'too-long' } })
    expect((await fromKit(page, 'host/checkpointDelete', { path: 'Logo.dxf', id: checkpoint.id })).error).toBeUndefined()
    // The host's own checkpoint of the later write stays.
    const left = await fromKit(page, 'host/checkpointList', { path: 'Logo.dxf' })
    expect(left.result).toMatchObject({ checkpoints: [{ origin: 'save', version: Buffer.from([7]).toString('base64') }], more: false })
    // Only this editor's document.
    expect((await fromKit(page, 'host/checkpointList', { path: 'Other.dxf' })).error).toBeTruthy()

    // View state: kept in the app's data, never in the workspace, and read back whole.
    expect((await fromKit(page, 'host/viewStateWrite', { path: 'Logo.dxf', state: { v: 1, zoom: 2 } }, { bytes: [9, 8, 7] })).error).toBeUndefined()
    expect((await fromKit(page, 'host/viewStateRead', { path: 'Logo.dxf' })).result).toEqual({ state: { v: 1, zoom: 2 }, bytes: { byteLength: 3 } })
    const kept = await fs.readdir(path.join(host.dataDir, 'view-state'), { recursive: true })
    expect(kept.some((name) => String(name).endsWith('.bin'))).toBe(true)
    expect(host.calls.filter((call) => call.command === 'write_view_state')).toHaveLength(1)
    expect((await fromKit(page, 'host/viewStateWrite', { path: 'Logo.dxf', state: { text: 'x'.repeat(256 * 1024) } })).error).toMatchObject({ code: -32000, data: { reason: 'too-large' } })
    expect((await fromKit(page, 'host/viewStateWrite', { path: 'Logo.dxf', state: null })).error).toBeUndefined()
    expect((await fromKit(page, 'host/viewStateRead', { path: 'Logo.dxf' })).result).toEqual({ state: null })
  } finally {
    await host.dispose()
  }
})
