import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { useDesktopFileOpens } from './useDesktopFileOpens'

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

/** The external files whose editor opens; any other could not be opened. */
const editorOpens = vi.hoisted(() => new Set<string>())
vi.mock('@/features/kits/public', () => ({
  openExternalDocument: ({ token, name }: { token: string; name: string }) => ({ id: `external-${token}`, format: name.split('.').pop() }),
  whenUntitledDocumentOpens: async (id: string) => editorOpens.has(id),
  whenKitDocumentMounted: async () => null,
}))
/** The external files the read-only Viewer showed; any other could not be read. */
const viewerShows = vi.hoisted(() => new Set<string>())
vi.mock('@/features/workspace/lib/viewerShown', () => ({
  whenViewerShown: async (source: { untitledId?: string }) => viewerShows.has(source.untitledId ?? ''),
}))
vi.mock('@/lib/notify', () => ({ notify: { info: vi.fn(), error: vi.fn() } }))
const opened = vi.hoisted(() => [] as Array<string | null>)
vi.mock('@/services/desktopState', () => ({ recordOpenedDocument: async (kind: string | null) => void opened.push(kind) }))
// The `ink` kit edits `ink` files; no kit edits `txt`.
vi.mock('@/services/workspaceFormats', () => ({ kitForWorkspaceFormat: (format: string) => (format === 'ink' ? { name: 'ink' } : undefined) }))

afterEach(() => {
  delete window.kitionDesktop
  editorOpens.clear()
  viewerShows.clear()
  opened.length = 0
})

describe('a file opened from Finder or Explorer, outside the workspace, and Getting Started', () => {
  it('counts as the person\'s open once its editor or the Viewer shows it, and not when it could not be opened', async () => {
    editorOpens.add('external-good')
    viewerShows.add('external-text')
    window.kitionDesktop = {
      ListenForFileOpens: async (listener: () => void) => {
        queueMicrotask(listener)
        return () => {}
      },
      TakeOpenFiles: vi.fn().mockResolvedValueOnce([
        { external: 'good', name: 'Plan.ink' },
        { external: 'broken', name: 'Gone.ink' },
        { external: 'text', name: 'Notes.txt' },
        { external: 'unreadable', name: 'Lost.txt' },
      ]).mockResolvedValue([]),
      ReadExternalFile: async () => new ArrayBuffer(0),
    } as never
    function Surface() {
      useDesktopFileOpens('/workspace', async () => undefined)
      return null
    }
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Surface />))
    await vi.waitFor(() => expect(opened).toHaveLength(2))
    // The editor of `Plan.ink` opened it; `Gone.ink` never opened; the Viewer shows `Notes.txt`, not `Lost.txt`.
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect([...opened].sort()).toEqual(['ink', null].sort())
    await act(async () => root.unmount())
  })
})
