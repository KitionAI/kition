import { describe, expect, it } from 'vitest'

import { resolveInitialDocumentPath } from './initialDocument'

const items = [
  { path: 'Home.md' },
  { path: 'notes/a.md' },
  { path: 'data/leads.ktable', format: 'table' as const },
  { path: 'assets/logo.png' },
]

describe('resolveInitialDocumentPath', () => {
  it('prefers the explicit path, then the open document, then the last active one, then Home', () => {
    expect(resolveInitialDocumentPath(items, { preferredPath: 'notes/a.md', activeDocumentPath: 'Home.md' })).toBe('notes/a.md')
    expect(resolveInitialDocumentPath(items, { activeDocumentPath: 'notes/a.md', lastActivePath: 'Home.md' })).toBe('notes/a.md')
    expect(resolveInitialDocumentPath(items, { lastActivePath: 'notes/a.md' })).toBe('notes/a.md')
    expect(resolveInitialDocumentPath(items, {})).toBe('Home.md')
  })

  it('skips candidates that are no longer listed or not editable and falls back to the first editable file', () => {
    expect(resolveInitialDocumentPath(items, { preferredPath: 'gone.md', lastActivePath: 'assets/logo.png' })).toBe('Home.md')
    expect(resolveInitialDocumentPath([{ path: 'assets/logo.png' }, { path: 'z.md' }], {})).toBe('z.md')
    expect(resolveInitialDocumentPath([{ path: 'assets/logo.png' }], {})).toBe('')
  })

  it('opens nothing in place of an explicit file that is not a document', () => {
    expect(resolveInitialDocumentPath([{ path: 'assets/logo.png' }, { path: 'z.md' }], { preferredPath: 'assets/logo.png' })).toBe('')
    expect(resolveInitialDocumentPath(items, { preferredPath: 'data/leads.ktable', lastActivePath: 'notes/a.md' })).toBe('')
  })

  it('on a refresh inside the open workspace opens only the explicit document, never a closed one', () => {
    const refresh = { lastActivePath: 'notes/a.md', restore: false }
    expect(resolveInitialDocumentPath(items, { ...refresh, preferredPath: 'notes/a.md' })).toBe('notes/a.md')
    expect(resolveInitialDocumentPath(items, { ...refresh, preferredPath: 'assets/logo.png' })).toBe('')
    expect(resolveInitialDocumentPath(items, { ...refresh, preferredPath: 'gone.md', activeDocumentPath: 'notes/a.md' })).toBe('')
    expect(resolveInitialDocumentPath(items, refresh)).toBe('')
  })
})
