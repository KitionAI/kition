import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const recorded = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', () => ({ recordChecklistItem: (item: string) => void recorded.push(item), recordFeatureUsed: () => Promise.resolve() }))
// The document store: the document's id, and its history (which a test may fail to read).
const desktop = vi.hoisted(() => ({ readDocumentIndex: vi.fn(), readDocumentHistory: vi.fn(), readKitCheckpoint: vi.fn(), compareDocumentStates: vi.fn() }))
vi.mock('@/services/desktop', () => ({
  ...desktop,
  CURRENT_DOCUMENT_STATE: 'current',
  documentStoreStatus: async () => ({ writable: true }),
  onDocumentStoreAccess: () => () => undefined,
}))
vi.mock('@/features/kits/public', () => ({ KitFrame: () => createElement('div', { 'data-testid': 'kit-frame' }) }))
vi.mock('./historyDocuments', () => ({ historyDocumentFor: (path: string) => ({ path, kitId: 'kit.sample', restore: vi.fn() }) }))

import { DocumentHistoryHost, requestDocumentHistory } from './DocumentHistoryHost'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const PATH = 'Notes/Plan.md'
let container: HTMLDivElement
let root: Root | null = null

beforeEach(async () => {
  desktop.readDocumentIndex.mockResolvedValue({ entries: { [PATH]: 'doc-1' }, version: '1' })
  desktop.readDocumentHistory.mockResolvedValue([{ id: 'c1', time: 1_000, origin: 'save', version: 'AQ==' }])
  desktop.readKitCheckpoint.mockResolvedValue({ checkpoint: { id: 'c1' }, snapshot: new Uint8Array([1]), blobs: new Uint8Array() })
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(DocumentHistoryHost, { kitFor: () => null }))
  })
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  recorded.length = 0
  vi.clearAllMocks()
})

const settle = async () => {
  for (let round = 0; round < 5; round += 1) await act(async () => { await Promise.resolve() })
}

describe("a document's history and Getting Started", () => {
  it('checks off "look at a document\'s history" once the window shows a history it read', async () => {
    await act(async () => window.dispatchEvent(new CustomEvent('kition:history:open', { detail: {} })))
    expect(recorded).toEqual([])
    await act(async () => requestDocumentHistory(PATH))
    await settle()
    expect(desktop.readDocumentHistory).toHaveBeenCalled()
    expect(recorded).toEqual(['history'])
  })

  it('checks off nothing when the history could not be read', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    desktop.readDocumentHistory.mockRejectedValue(new Error('the store is gone'))
    await act(async () => requestDocumentHistory(PATH))
    await settle()
    expect(document.body.textContent).toContain('Could not read')
    expect(recorded).toEqual([])
  })
})
