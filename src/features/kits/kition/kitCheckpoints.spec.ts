import { afterEach, describe, expect, it, vi } from 'vitest'

const store = vi.hoisted(() => ({
  readDocumentIndex: vi.fn(),
  findKitCheckpoint: vi.fn(),
  listKitCheckpoints: vi.fn(),
  updateKitCheckpoint: vi.fn(),
  deleteKitCheckpoint: vi.fn(),
  readKitCheckpoint: vi.fn(),
  readViewState: vi.fn(),
  writeViewState: vi.fn(),
  servesKitCheckpoints: vi.fn(() => true),
  servesViewState: vi.fn(() => true),
  keepsDocumentData: vi.fn(() => true),
  uint8ArrayToBase64: vi.fn(),
  isDocumentDataConflict: vi.fn(),
  DOCUMENT_DATA_NOT_KEPT: 'DOCUMENT_DATA_NOT_KEPT',
}))
const writeKitKdmState = vi.hoisted(() => vi.fn())
vi.mock('./kitionHost', () => ({ writeKitKdmState }))
const bindDocumentId = vi.hoisted(() => vi.fn())
vi.mock('@/services/desktop', () => store)
vi.mock('@/lib/documentIndex', () => ({ bindDocumentId }))

import { KitRpcError } from '@kition/sdk/protocol'
import { KITION_CHECKPOINTS, KITION_VIEW_STATE, checkpointBeforeAgentWrite, kitHistoryHandlers, kitStoreError, kdmStateWriteCheckpoint } from './kitCheckpoints'

const DOC = '0199c2a4-7b3e-7cde-8f00-1234567890ab'
const checkpoint = { id: 'c1', time: 1, origin: 'kit', label: 'Draft', version: 'AQI=' }

function reason(error: unknown) {
  return error instanceof KitRpcError ? (error.data as { reason?: string } | undefined)?.reason : undefined
}

afterEach(() => {
  for (const mock of Object.values(store)) if (typeof mock === 'function') mock.mockReset()
  store.servesKitCheckpoints.mockImplementation(() => true)
  store.servesViewState.mockImplementation(() => true)
  store.keepsDocumentData.mockImplementation(() => true)
  bindDocumentId.mockReset()
  writeKitKdmState.mockReset()
})

describe('kit checkpoints over the document store', () => {
  it("passes the store's refusals on as the protocol's reasons", () => {
    const cases = [
      ['DOCUMENT_CHECKPOINT_NOT_FOUND', 'not-found'],
      ['DOCUMENT_CHECKPOINT_TOO_LONG', 'too-long'],
      ['DOCUMENT_CHECKPOINT_READ_ONLY', 'read-only'],
      ['DOCUMENT_STORE_READ_ONLY', 'read-only'],
      ['VIEW_STATE_TOO_LARGE', 'too-large'],
    ]
    for (const [code, expected] of cases) expect(reason(kitStoreError(new Error(code)))).toBe(expected)
    const other = new Error('disk full')
    expect(kitStoreError(other)).toBe(other)
  })

  it("lists, finds, updates and deletes a document's checkpoints by its id", async () => {
    store.readDocumentIndex.mockResolvedValue({ entries: { 'a.kdesign': DOC }, version: 'v' })
    store.listKitCheckpoints.mockResolvedValue({ checkpoints: [checkpoint], more: true })
    await expect(KITION_CHECKPOINTS.list({ path: 'a.kdesign', labelled: true, limit: 1 })).resolves.toEqual({ checkpoints: [checkpoint], more: true })
    expect(store.listKitCheckpoints).toHaveBeenCalledWith(DOC, { labelled: true, limit: 1 })
    store.findKitCheckpoint.mockResolvedValue(checkpoint)
    await expect(KITION_CHECKPOINTS.find({ path: 'a.kdesign', id: 'c1' })).resolves.toEqual(checkpoint)
    store.updateKitCheckpoint.mockResolvedValue({ ...checkpoint, label: 'Final' })
    await expect(KITION_CHECKPOINTS.update({ path: 'a.kdesign', id: 'c1', label: 'Final' })).resolves.toEqual({ checkpoint: { ...checkpoint, label: 'Final' } })
    expect(store.updateKitCheckpoint).toHaveBeenCalledWith(DOC, 'c1', { label: 'Final' })
    store.deleteKitCheckpoint.mockRejectedValueOnce(new Error('DOCUMENT_CHECKPOINT_READ_ONLY'))
    expect(reason(await KITION_CHECKPOINTS.delete({ path: 'a.kdesign', id: 'c1' }).catch((error: unknown) => error))).toBe('read-only')
  })

  it('knows no checkpoint of a document the store does not hold', async () => {
    store.readDocumentIndex.mockResolvedValue({ entries: {}, version: null })
    await expect(KITION_CHECKPOINTS.list({ path: 'new.kdesign' })).resolves.toEqual({ checkpoints: [], more: false })
    await expect(KITION_CHECKPOINTS.find({ path: 'new.kdesign', id: 'c1' })).resolves.toBeNull()
    expect(reason(await KITION_CHECKPOINTS.list({ path: 'new.kdesign', before: 'c1' }).catch((error: unknown) => error))).toBe('not-found')
    expect(reason(await KITION_CHECKPOINTS.read({ path: 'new.kdesign', id: 'c1' }).catch((error: unknown) => error))).toBe('not-found')
    expect(store.listKitCheckpoints).not.toHaveBeenCalled()
  })

  it('reads the snapshot a checkpoint keeps and its blobs, whatever was written since (UI-C4)', async () => {
    store.readDocumentIndex.mockResolvedValue({ entries: { 'a.kdesign': DOC }, version: 'v' })
    store.readKitCheckpoint.mockResolvedValue({ checkpoint, snapshot: new Uint8Array([1, 2]), blobs: new Uint8Array([7]) })
    const read = await KITION_CHECKPOINTS.read({ path: 'a.kdesign', id: 'c1' })
    expect(read.checkpoint).toEqual(checkpoint)
    expect(new Uint8Array(read.snapshot)).toEqual(new Uint8Array([1, 2]))
    expect(new Uint8Array(read.blobs)).toEqual(new Uint8Array([7]))
    expect(store.readKitCheckpoint).toHaveBeenCalledWith(DOC, 'c1')
    store.readKitCheckpoint.mockRejectedValueOnce(new Error('DOCUMENT_CHECKPOINT_NOT_FOUND'))
    expect(reason(await KITION_CHECKPOINTS.read({ path: 'a.kdesign', id: 'c2' }).catch((error: unknown) => error))).toBe('not-found')
  })

  it('records the kit checkpoint a KDM state write asks for, the host save otherwise', () => {
    expect(kdmStateWriteCheckpoint({ label: 'Draft', description: 'For review' }, 'person')).toEqual({ origin: 'kit', author: 'user:local', label: 'Draft', description: 'For review' })
    expect(kdmStateWriteCheckpoint(undefined, 'agent')).toEqual({ origin: 'agent', author: 'agent:kition' })
    expect(kdmStateWriteCheckpoint(undefined, 'person')).toEqual({ origin: 'save', author: 'user:local' })
  })
})

describe('kit view state over the app data', () => {
  it('reads and writes it under the document id, and deletes it with null', async () => {
    store.readDocumentIndex.mockResolvedValue({ entries: { 'a.kdesign': DOC }, version: 'v' })
    store.readViewState.mockResolvedValue({ state: { v: 1 }, bytes: new Uint8Array([1, 2]) })
    const read = await KITION_VIEW_STATE.read({ path: 'a.kdesign' })
    expect(read.state).toEqual({ v: 1 })
    expect(new Uint8Array(read.bytes ?? new ArrayBuffer(0))).toEqual(new Uint8Array([1, 2]))

    bindDocumentId.mockResolvedValue(DOC)
    await KITION_VIEW_STATE.write({ path: 'a.kdesign', state: { v: 2 } })
    expect(store.writeViewState).toHaveBeenCalledWith(DOC, { v: 2 }, undefined)
    await KITION_VIEW_STATE.write({ path: 'a.kdesign', state: null })
    expect(store.writeViewState).toHaveBeenLastCalledWith(DOC, null, undefined)
    expect(bindDocumentId).toHaveBeenCalledTimes(1)

    store.writeViewState.mockRejectedValueOnce(new Error('VIEW_STATE_TOO_LARGE'))
    expect(reason(await KITION_VIEW_STATE.write({ path: 'a.kdesign', state: { v: 3 } }).catch((error: unknown) => error))).toBe('too-large')
  })

  it('reads none for a document the store does not know, and deletes nothing', async () => {
    store.readDocumentIndex.mockResolvedValue({ entries: {}, version: null })
    await expect(KITION_VIEW_STATE.read({ path: 'b.kdesign' })).resolves.toEqual({ state: null })
    await KITION_VIEW_STATE.write({ path: 'b.kdesign', state: null })
    expect(store.writeViewState).not.toHaveBeenCalled()
  })
})

describe("the kit editor's history handlers", () => {
  const checkPath = (wanted: string, path: string) => {
    if (wanted !== path) throw new Error(`${wanted} is not this editor's document`)
    return wanted
  }
  const kdmState = { snapshot: new ArrayBuffer(1), blobs: new ArrayBuffer(0), fileStamp: 's', version: new Uint8Array([1, 2]).buffer }

  it('records the checkpoint a KDM state write asks for and answers it', async () => {
    const handlers = kitHistoryHandlers({ path: 'a.kdesign', kitId: 'kit.design', preview: false, lastBy: () => 'person', checkPath })
    writeKitKdmState.mockResolvedValue({ checkpoint })
    await expect(handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState, checkpoint: { origin: 'kit', label: 'Draft' } })).resolves.toEqual({ checkpoint })
    expect(writeKitKdmState).toHaveBeenCalledWith('a.kdesign', 'kit.design', kdmState, { checkpoint: { origin: 'kit', author: 'user:local', label: 'Draft' } })
    await handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })
    expect(writeKitKdmState).toHaveBeenLastCalledWith('a.kdesign', 'kit.design', kdmState, { checkpoint: { origin: 'save', author: 'user:local' } })
  })

  it("tells the kit of another writer's data as the protocol's conflict, and writes a Save As without it", async () => {
    const held = {}
    let destination: string | undefined
    const handlers = kitHistoryHandlers({ path: 'a.kdesign', kitId: 'kit.design', preview: false, lastBy: () => 'person', checkPath, saveDestination: () => destination, held })
    store.isDocumentDataConflict.mockImplementation((error: unknown) => String(error).includes('DOCUMENT_DATA_CONFLICT'))
    writeKitKdmState.mockRejectedValueOnce(new Error('DOCUMENT_DATA_CONFLICT: committed since'))
    const refused = await Promise.resolve(handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })).catch((error: unknown) => error)
    expect(reason(refused)).toBe('conflict')
    expect(writeKitKdmState.mock.lastCall?.[3].held).toBe(held)
    const full = new Error('disk full')
    writeKitKdmState.mockRejectedValueOnce(full)
    await expect(handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })).rejects.toBe(full)
    destination = 'copy.kdesign'
    writeKitKdmState.mockResolvedValue({})
    await handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })
    expect(writeKitKdmState.mock.lastCall?.[3]).not.toHaveProperty('held')
  })

  it('writes over the data the replaced file had, never over the data the editor itself read', async () => {
    store.isDocumentDataConflict.mockImplementation((error: unknown) => String(error).includes('DOCUMENT_DATA_CONFLICT'))
    const replaced = { current: { fileId: DOC, generation: 4 } }
    // A Save As of an open document, and the first save of an untitled one over a file of its own name.
    for (const [path, target, preview] of [['a.kdesign', 'copy.kdesign', false], ['a.kdesign', 'a.kdesign', true]] as const) {
      const handlers = kitHistoryHandlers({ path, kitId: 'kit.design', preview, lastBy: () => 'person', checkPath, saveDestination: () => target, held: {}, replaced: () => replaced })
      writeKitKdmState.mockResolvedValueOnce({})
      await handlers.kdmStateWrite?.({ path, ...kdmState })
      expect(writeKitKdmState.mock.lastCall?.[0]).toBe(target)
      expect(writeKitKdmState.mock.lastCall?.[3].held).toBe(replaced)
      writeKitKdmState.mockRejectedValueOnce(new Error('DOCUMENT_DATA_CONFLICT: committed since'))
      const refused = await Promise.resolve(handlers.kdmStateWrite?.({ path, ...kdmState })).catch((error: unknown) => error)
      expect(reason(refused)).toBe('conflict')
      expect(String(refused)).toContain(target)
    }
  })

  it('says which document a conflict refused: its own, or the file a Save As or a first save wrote', async () => {
    store.isDocumentDataConflict.mockImplementation((error: unknown) => String(error).includes('DOCUMENT_DATA_CONFLICT'))
    const heard: Array<string | undefined> = []
    for (const [target, preview] of [[undefined, false], ['a.kdesign', false], ['copy.kdesign', false], ['a.kdesign', true]] as const) {
      const handlers = kitHistoryHandlers({ path: 'a.kdesign', kitId: 'kit.design', preview, lastBy: () => 'person', checkPath, saveDestination: () => target, refused: (destination) => heard.push(destination) })
      writeKitKdmState.mockRejectedValueOnce(new Error('disk full'))
      await expect(handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })).rejects.toThrow('disk full')
      writeKitKdmState.mockRejectedValueOnce(new Error('DOCUMENT_DATA_CONFLICT: committed since'))
      await expect(handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })).rejects.toThrow('changed elsewhere')
    }
    expect(heard).toEqual([undefined, undefined, 'copy.kdesign', 'a.kdesign'])
  })

  it("serves only this editor's document", async () => {
    const handlers = kitHistoryHandlers({ path: 'a.kdesign', kitId: 'kit.design', preview: false, lastBy: () => 'agent', checkPath })
    expect(() => handlers.checkpoints?.list({ path: 'other.kdesign' })).toThrow(/not this editor's document/)
    expect(() => handlers.viewState?.read({ path: 'other.kdesign' })).toThrow(/not this editor's document/)
    store.readDocumentIndex.mockResolvedValue({ entries: {}, version: null })
    await expect(handlers.viewState?.read({ path: 'a.kdesign' })).resolves.toEqual({ state: null })
  })

  it('offers a preview, or a page without the desktop shell, neither checkpoints nor view state', async () => {
    const preview = kitHistoryHandlers({ path: 'a.kdesign', kitId: 'kit.design', preview: true, lastBy: () => 'person', checkPath })
    expect(preview.checkpoints).toBeUndefined()
    expect(preview.viewState).toBeUndefined()
    await expect(preview.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })).resolves.toEqual({})
    expect(writeKitKdmState).not.toHaveBeenCalled()
    store.servesKitCheckpoints.mockImplementation(() => false)
    store.servesViewState.mockImplementation(() => false)
    const browser = kitHistoryHandlers({ path: 'a.kdesign', kitId: 'kit.design', preview: false, lastBy: () => 'person', checkPath })
    expect(browser.checkpoints).toBeUndefined()
    expect(browser.viewState).toBeUndefined()
  })

  it('never says it kept the comments of a file from outside the workspace, when only document data could hold them', async () => {
    const outside = kitHistoryHandlers({ path: 'Plan.md', kitId: 'kit.note', preview: true, outside: true, lastBy: () => 'person', checkPath })
    const part = (role: 'home' | 'mirror', threads: unknown[]) => ({ format: 'kition-comments/1', role, threads }) as never
    const write = (comments: never) => outside.kdmStateWrite?.({ path: 'Plan.md', ...kdmState, comments })
    await expect(write(part('home', [{ id: 'thread:t1' }]))).rejects.toThrow(/DOCUMENT_DATA_NOT_KEPT/)
    // The file holds a mirror part's comments itself, and an empty part loses nothing.
    await expect(write(part('mirror', [{ id: 'thread:t1' }]))).resolves.toEqual({})
    await expect(write(part('home', []))).resolves.toEqual({})
    expect(writeKitKdmState).not.toHaveBeenCalled()
  })

  it('fails a KDM state write in the browser preview, which keeps it for the session only, so the kit tells the person', async () => {
    store.keepsDocumentData.mockImplementation(() => false)
    writeKitKdmState.mockResolvedValue({})
    const handlers = kitHistoryHandlers({ path: 'a.kdesign', kitId: 'kit.design', preview: false, lastBy: () => 'person', checkPath })
    await expect(handlers.kdmStateWrite?.({ path: 'a.kdesign', ...kdmState })).rejects.toThrow(/DOCUMENT_DATA_NOT_KEPT/)
    expect(writeKitKdmState).toHaveBeenCalledTimes(1)
  })
})

describe("the checkpoint before an agent's write", () => {
  const kdmState = (bytes: number[]) => ({ capabilities: ['kdm-state'], kdmState: { version: async () => new Uint8Array(bytes).buffer } }) as never
  const known = (version: string) => {
    store.uint8ArrayToBase64.mockImplementation((bytes: Uint8Array) => Buffer.from(bytes).toString('base64'))
    store.readDocumentIndex.mockResolvedValue({ entries: { 'deck.kslide': DOC } })
    store.listKitCheckpoints.mockResolvedValue({ checkpoints: [{ ...checkpoint, version }], more: false })
  }

  it('saves first when no checkpoint holds the document as it is now', async () => {
    known('AQI=')
    const save = vi.fn(async () => true)
    await checkpointBeforeAgentWrite('deck.kslide', kdmState([1, 2, 3]), save)
    expect(store.listKitCheckpoints).toHaveBeenCalledWith(DOC, { limit: 1 })
    expect(save).toHaveBeenCalledOnce()
  })

  it('saves first a document the store holds nothing of yet', async () => {
    store.uint8ArrayToBase64.mockImplementation((bytes: Uint8Array) => Buffer.from(bytes).toString('base64'))
    store.readDocumentIndex.mockResolvedValue({ entries: {} })
    const save = vi.fn(async () => true)
    await checkpointBeforeAgentWrite('deck.kslide', kdmState([1]), save)
    expect(store.listKitCheckpoints).not.toHaveBeenCalled()
    expect(save).toHaveBeenCalledOnce()
  })

  it('leaves a document at its newest checkpoint alone, and records nothing without a KDM state or the store', async () => {
    known('AQI=')
    const save = vi.fn(async () => true)
    await checkpointBeforeAgentWrite('deck.kslide', kdmState([1, 2]), save)
    await checkpointBeforeAgentWrite('deck.kslide', { capabilities: [], kdmState: {} } as never, save)
    store.servesKitCheckpoints.mockImplementation(() => false)
    await checkpointBeforeAgentWrite('deck.kslide', kdmState([9]), save)
    expect(save).not.toHaveBeenCalled()
  })
})
