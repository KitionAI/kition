import { afterEach, describe, expect, it, vi } from 'vitest'

const documents = vi.hoisted(() => ({ historyDocumentFor: vi.fn() }))
vi.mock('./historyDocuments', () => documents)
vi.mock('@/features/kits/public', () => ({ KitFrame: () => null }))

import { showDocumentHistory } from './DocumentHistoryHost'

describe('showDocumentHistory', () => {
  afterEach(() => vi.clearAllMocks())

  it('asks the window to open the history of a document that has one, and answers whether it did', () => {
    const opened = vi.fn()
    window.addEventListener('kition:history:open', opened)
    documents.historyDocumentFor.mockReturnValueOnce({ path: 'Notes/plan.md', kitId: 'kit.sample', restore: vi.fn() })
    expect(showDocumentHistory('Notes/plan.md')).toBe(true)
    expect(opened).toHaveBeenCalledOnce()
    expect((opened.mock.calls[0][0] as CustomEvent<{ path: string }>).detail).toEqual({ path: 'Notes/plan.md' })
    documents.historyDocumentFor.mockReturnValueOnce(null)
    expect(showDocumentHistory('Notes/other.md')).toBe(false)
    expect(opened).toHaveBeenCalledOnce()
    window.removeEventListener('kition:history:open', opened)
  })
})
