import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { DocumentStateDiff } from '@/services/desktop'

const desktop = vi.hoisted(() => ({
  readDocumentIndex: vi.fn(),
  readDocumentHistory: vi.fn(),
  readKitCheckpoint: vi.fn(),
  compareDocumentStates: vi.fn(),
}))

vi.mock('@/services/desktop', () => ({ ...desktop, CURRENT_DOCUMENT_STATE: 'current' }))
vi.mock('@/features/kits/public', () => ({ KitFrame: () => createElement('div', { 'data-testid': 'kit-frame' }) }))
vi.mock('./historyDocuments', () => ({
  historyDocumentFor: (path: string) => ({ path, kitId: 'kit.sample', restore: vi.fn() }),
}))

import { DocumentHistoryDialog } from './DocumentHistoryDialog'

const STORE_ID = 'doc-1'
const entries = [
  { id: 'c3', time: 3_000, origin: 'save', author: 'user:local', version: 'Aw==' },
  { id: 'c2', time: 2_000, origin: 'agent', author: 'agent:1', version: 'Ag==' },
  { id: 'c1', time: 1_000, origin: 'open', version: 'AQ==' },
]

const diff: DocumentStateDiff = {
  created: [{ id: 'p3', type: 'Paragraph', fields: ['text'] }],
  changed: [
    {
      id: 'p1',
      type: 'Paragraph',
      fields: ['level', 'text'],
      edits: [
        { field: 'level', before: 0, after: 2 },
        { field: 'text', before: 'Ship the beta', after: 'Ship the release' },
      ],
    },
  ],
  moved: [],
  deleted: [{ id: 'p2', type: 'Heading', fields: [] }],
  texts: [
    { id: 'p1', field: 'text', before: 'Plan\nShip the beta', after: 'Plan\nShip the release' },
    { id: 'p3', field: 'text', before: '', after: 'New line' },
  ],
}

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
  desktop.readDocumentIndex.mockResolvedValue({ entries: { 'Notes/plan.md': STORE_ID }, version: '1' })
  desktop.readDocumentHistory.mockResolvedValue(entries)
  desktop.readKitCheckpoint.mockResolvedValue({ checkpoint: entries[0], snapshot: new Uint8Array([1]), blobs: new Uint8Array() })
  desktop.compareDocumentStates.mockResolvedValue(diff)
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
  vi.clearAllMocks()
})

const byTestId = (id: string) => document.body.querySelector<HTMLElement>(`[data-testid="${id}"]`)
const allByTestId = (id: string) => [...document.body.querySelectorAll<HTMLElement>(`[data-testid="${id}"]`)]

async function settle() {
  for (let round = 0; round < 5; round += 1) await act(async () => { await Promise.resolve() })
}

async function open() {
  await act(async () => {
    root!.render(createElement(DocumentHistoryDialog, { path: 'Notes/plan.md', onClose: () => undefined, kitFor: () => null }))
  })
  await settle()
}

async function click(element: HTMLElement | null | undefined) {
  expect(element).toBeTruthy()
  await act(async () => element!.click())
  await settle()
}

describe('DocumentHistoryDialog compare modes', () => {
  it('shows the preview first and offers the two comparisons for a chosen version', async () => {
    await open()
    expect(byTestId('history-modes')).toBeNull()
    await click(allByTestId('history-entry')[1])
    expect(byTestId('history-modes')).toBeTruthy()
    expect(byTestId('history-mode-preview')?.getAttribute('aria-pressed')).toBe('true')
    expect(byTestId('history-preview')).toBeTruthy()
    expect(desktop.compareDocumentStates).not.toHaveBeenCalled()
  })

  it('compares the checkpoint before the chosen one with it for "Changes in this version"', async () => {
    await open()
    await click(allByTestId('history-entry')[1])
    await click(byTestId('history-mode-version'))
    expect(desktop.compareDocumentStates).toHaveBeenLastCalledWith(STORE_ID, 'c1', 'c2')
    expect(byTestId('history-compare-summary')?.textContent).toBe('1 added · 1 changed · 1 removed')
    const types = byTestId('history-compare-types')?.textContent ?? ''
    expect(types).toContain('Heading · 1 removed')
    expect(types).toContain('Paragraph · 1 added, 1 changed')
    const texts = allByTestId('history-text-change')
    expect(texts).toHaveLength(2)
    expect(texts[0].textContent).toContain('Paragraph · text')
    const removed = texts[0].querySelector('[data-line="removed"]')
    const added = texts[0].querySelector('[data-line="added"]')
    expect(removed?.querySelector('mark[data-word="removed"]')?.textContent).toBe('beta')
    expect(added?.querySelector('mark[data-word="added"]')?.textContent).toBe('release')
    // The text field is shown as lines, not again as a field edit.
    const edits = allByTestId('history-field-edit')
    expect(edits).toHaveLength(1)
    expect(edits[0].textContent).toBe('Paragraph·level:0→2')
  })

  it('compares the chosen version with the last saved state for "Compare with current"', async () => {
    await open()
    await click(allByTestId('history-entry')[1])
    await click(byTestId('history-mode-current'))
    expect(desktop.compareDocumentStates).toHaveBeenLastCalledWith(STORE_ID, 'c2', 'current')
    expect(byTestId('history-compare')).toBeTruthy()
  })

  it('compares the oldest version with an empty document, and follows the chosen version', async () => {
    await open()
    await click(allByTestId('history-entry')[2])
    await click(byTestId('history-mode-version'))
    expect(desktop.compareDocumentStates).toHaveBeenLastCalledWith(STORE_ID, null, 'c1')
    await click(allByTestId('history-entry')[0])
    expect(desktop.compareDocumentStates).toHaveBeenLastCalledWith(STORE_ID, 'c2', 'c3')
  })

  it('says when nothing changed, and when the versions cannot be compared', async () => {
    desktop.compareDocumentStates.mockResolvedValueOnce({ created: [], changed: [], moved: [], deleted: [], texts: [] })
    await open()
    await click(allByTestId('history-entry')[0])
    await click(byTestId('history-mode-current'))
    expect(byTestId('history-compare-empty')?.textContent).toBe('No changes.')
    desktop.compareDocumentStates.mockRejectedValueOnce(new Error('DOCUMENT_STATE_NOT_COMPARABLE'))
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    await click(byTestId('history-mode-version'))
    expect(document.body.querySelector('[data-testid="history-comparison"] [role="alert"]')?.textContent).toBe("This document's versions cannot be compared.")
    warn.mockRestore()
  })
})

describe('DocumentHistoryDialog for an agent turn', () => {
  it('opens at the turn\'s last version, comparing the whole turn, and leaves the span for another version', async () => {
    await act(async () => {
      root!.render(createElement(DocumentHistoryDialog, { path: 'Notes/plan.md', range: { before: 'c1', after: 'c3' }, onClose: () => undefined, kitFor: () => null }))
    })
    await settle()
    expect(allByTestId('history-entry')[0].getAttribute('aria-current')).toBe('true')
    expect(byTestId('history-mode-range')?.getAttribute('aria-pressed')).toBe('true')
    expect(byTestId('history-mode-range')?.textContent).toBe('This AI turn')
    expect(desktop.compareDocumentStates).toHaveBeenLastCalledWith(STORE_ID, 'c1', 'c3')
    expect(byTestId('history-compare-summary')?.textContent).toBe('1 added · 1 changed · 1 removed')
    await click(allByTestId('history-entry')[1])
    expect(byTestId('history-mode-range')).toBeNull()
    expect(byTestId('history-mode-version')?.getAttribute('aria-pressed')).toBe('true')
    expect(desktop.compareDocumentStates).toHaveBeenLastCalledWith(STORE_ID, 'c1', 'c2')
  })
})
