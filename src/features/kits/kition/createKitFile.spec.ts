import { beforeEach, expect, it, vi } from 'vitest'

const made = vi.hoisted(() => ({ asked: [] as unknown[][], engine: {} as Record<string, unknown> }))
vi.mock('@kition/sdk/editor/engine', () => ({
  shareResources: (url: string) => made.asked.push(['share', url]),
  // As the SDK's: the document is prepared, then its file is written.
  createKitFile: async (host: { write: (path: string, bytes: Uint8Array) => Promise<void> }, manifest: unknown, path: string, size: unknown, prepare?: (engine: unknown) => Promise<void>, creation?: string) => {
    made.asked.push([host, manifest, path, size, creation])
    await prepare?.(made.engine)
    await host.write(path, new Uint8Array([1]))
  },
}))
const store = vi.hoisted(() => ({ putAsset: vi.fn() }))
vi.mock('@/services/desktopClient/assetStore', () => store)

import { createKitFile } from './createKitFile'

const manifest = { kitId: 'kit.memo', dir: 'memo-ui/engine', module: 'memo', documentClass: 'MemoFile' }
const size = { width: 10, height: 20 }
const HASH = 'a'.repeat(64)
const order: string[] = []
const host = { read: vi.fn(), stamp: vi.fn(), write: vi.fn(async (path: string) => void order.push(`write ${path}`)) }

/** An engine whose document names one attachment. */
const naming = { invoke: vi.fn(async (name: string, ref?: string) => {
  if (name === 'assets') return JSON.stringify([{ asset: `kition-asset:${HASH}`, mime: 'application/x-part', name: 'Part', size: 3 }])
  if (name === 'assetBytes' && ref === `kition-asset:${HASH}`) return new Uint8Array([7, 8, 9])
  throw new Error(`the kit module has no method ${name}`)
}) }

beforeEach(() => {
  made.asked.length = 0
  order.length = 0
  host.write.mockClear()
  store.putAsset.mockReset().mockImplementation(async () => {
    order.push('keep')
    return HASH
  })
  made.engine = { invoke: async (name: string) => Promise.reject(new Error(`the kit module has no method ${name}`)) }
})

it('makes a new file with the fonts this Kition keeps', async () => {
  await createKitFile(host, manifest, 'notes/a.memo', size, undefined, 'blank')
  expect(made.asked).toEqual([
    ['share', `${window.location.origin}/kits/resources/`],
    [host, manifest, 'notes/a.memo', size, 'blank'],
  ])
  expect(store.putAsset).not.toHaveBeenCalled()
  expect(order).toEqual(['write notes/a.memo'])
})

it('keeps what the new document names in the workspace before its file is written', async () => {
  made.engine = naming
  await createKitFile(host, manifest, 'a.memo', size, async () => void order.push('prepare'))
  expect(order).toEqual(['prepare', 'keep', 'write a.memo'])
  expect([...new Uint8Array(store.putAsset.mock.calls[0]![0] as ArrayBuffer)]).toEqual([7, 8, 9])
  expect(store.putAsset.mock.calls[0]![1]).toBe('application/x-part')
})

it('makes no file when the workspace does not take what it names', async () => {
  made.engine = naming
  store.putAsset.mockRejectedValue(new Error('the disk is full'))
  await expect(createKitFile(host, manifest, 'a.memo', size)).rejects.toThrow('the disk is full')
  store.putAsset.mockResolvedValue('b'.repeat(64))
  await expect(createKitFile(host, manifest, 'a.memo', size)).rejects.toThrow('are not in the new document')
  expect(host.write).not.toHaveBeenCalled()
})

it('does not take a failing engine for one without attachments', async () => {
  made.engine = { invoke: async () => Promise.reject(new Error('the engine stopped')) }
  await expect(createKitFile(host, manifest, 'a.memo', size)).rejects.toThrow('the engine stopped')
  expect(host.write).not.toHaveBeenCalled()
})
