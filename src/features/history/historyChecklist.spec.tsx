import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

const recorded = vi.hoisted(() => [] as string[])
vi.mock('@/services/desktopState', () => ({ recordChecklistItem: (item: string) => void recorded.push(item) }))
vi.mock('@/services/desktop', () => ({
  documentStoreStatus: async () => ({ writable: true }),
  onDocumentStoreAccess: () => () => undefined,
}))
vi.mock('./DocumentHistoryDialog', () => ({ DocumentHistoryDialog: ({ path }: { path: string }) => createElement('div', { 'data-testid': 'history-dialog' }, path) }))
vi.mock('./historyDocuments', () => ({ historyDocumentFor: () => null }))

import { DocumentHistoryHost, requestDocumentHistory } from './DocumentHistoryHost'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  recorded.length = 0
})

describe("a document's history and Getting Started", () => {
  it('checks off "look at a document\'s history" when the window shows a history', async () => {
    container = document.createElement('div')
    document.body.appendChild(container)
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(DocumentHistoryHost, { kitFor: () => null }))
    })
    expect(recorded).toEqual([])
    await act(async () => window.dispatchEvent(new CustomEvent('kition:history:open', { detail: {} })))
    expect(recorded).toEqual([])
    await act(async () => requestDocumentHistory('Notes/Plan.md'))
    expect(container.querySelector('[data-testid="history-dialog"]')?.textContent).toBe('Notes/Plan.md')
    expect(recorded).toEqual(['history'])
  })
})
