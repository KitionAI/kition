import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const opened = vi.hoisted(() => [] as Array<string | null>)
vi.mock('@/services/desktopState', () => ({ recordOpenedDocument: (kind: string | null) => void opened.push(kind) }))
vi.mock('@/services/desktop', () => ({
  listWorkspaceDocuments: vi.fn(async () => ({ items: [] })),
  subscribeWorkspaceDocumentExternalChanges: () => () => undefined,
}))
vi.mock('@/lib/documentIndex', () => ({ noteWorkspaceFiles: () => undefined, pruneDocumentStoreOnOpen: async () => undefined }))
vi.mock('@/features/workspace/lib/workspacePersistence', () => ({ writeLastActiveDocumentPath: () => undefined }))
// The documents whose editor opens at once; any other waits for the test to mount its editor
// (`editors.mount`), and ends in the cover that says it could not open when it never does.
const editors = vi.hoisted(() => ({ open: new Set<string>(), waiting: [] as Array<{ path: string; mount: () => void }> }))
vi.mock('@/features/kits/public', () => ({
  whenKitDocumentMounted: (path: string, _timeoutMs: number, signal?: AbortSignal) => (editors.open.has(path)
    ? Promise.resolve({ path })
    : new Promise((resolve) => {
      editors.waiting.push({ path, mount: () => resolve({ path }) })
      signal?.addEventListener('abort', () => resolve(null))
    })),
  whenUntitledDocumentOpens: async () => false,
}))
// The files the read-only Viewer shows; any other could not be read (missing, unreadable).
const viewerShows = vi.hoisted(() => new Set<string>())
vi.mock('@/features/workspace/lib/viewerShown', () => ({
  whenViewerShown: async (source: { path?: string }) => viewerShows.has(source.path ?? ''),
}))
// Two kits: one edits `ink` files, one only views `scan` files; no kit opens `binary`.
vi.mock('@/services/workspaceFormats', () => ({
  inferWorkspaceItemFormat: () => 'binary',
  kitForWorkspaceFormat: (format: string, options?: { views?: boolean }) =>
    format === 'ink' ? { name: 'ink' } : format === 'scan' && options?.views ? { name: 'scanner' } : undefined,
}))

import { useWorkspaceFileOpener } from './useWorkspaceFileOpener'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

type Opener = ReturnType<typeof useWorkspaceFileOpener>
let container: HTMLDivElement
let root: Root | null = null

async function mountOpener() {
  const tabs: string[] = []
  const latest: { opener: Opener | null } = { opener: null }
  function Probe({ rootPath }: { rootPath: string }) {
    latest.opener = useWorkspaceFileOpener({
      rootPath,
      files: [
        { path: 'Plan.kink', name: 'Plan.kink', type: 'file', format: 'ink' },
        { path: 'Receipt.scan', name: 'Receipt.scan', type: 'file', format: 'scan' },
        { path: 'Archive.zip', name: 'Archive.zip', type: 'file', format: 'binary' },
      ] as never,
      onError: () => undefined,
      onFeedback: () => undefined,
      onOpenFileViewerTab: (path) => void tabs.push(path),
      setTreeItems: () => undefined,
    })
    return null
  }
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(Probe, { rootPath: '/A' }))
  })
  /** Another workspace opens in this window. */
  const switchTo = (rootPath: string) => act(async () => root!.render(createElement(Probe, { rootPath })))
  return { opener: () => latest.opener!, tabs, switchTo }
}

beforeEach(() => {
  editors.open.clear()
  editors.open.add('Plan.kink')
  editors.waiting.length = 0
  viewerShows.clear()
  viewerShows.add('Receipt.scan')
  viewerShows.add('Archive.zip')
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  opened.length = 0
})

describe('opening a file and Getting Started', () => {
  it('records each file the person opens with the kit that edits it, for "open a file" and "a second kind"', async () => {
    const { opener, tabs } = await mountOpener()
    await act(async () => opener().openDocument('Plan.kink'))
    await act(async () => opener().openDocument('Receipt.scan'))
    await act(async () => opener().openDocument('Archive.zip'))
    expect(tabs).toEqual(['Plan.kink', 'Receipt.scan', 'Archive.zip'])
    // The read-only Viewer shows a file a kit only views: an opened file, of no kind.
    expect(opened).toEqual(['ink', null, null])
  })

  it('records a file the read-only Viewer shows only once it showed it, not one it could not read', async () => {
    const { opener } = await mountOpener()
    viewerShows.delete('Archive.zip')
    await act(async () => opener().openDocument('Archive.zip'))
    await act(async () => opener().openDocument('Receipt.scan'))
    expect(opened).toEqual([null])
  })

  it('records nothing when the editor opens the document only after another workspace opened', async () => {
    const { opener, switchTo } = await mountOpener()
    editors.open.clear()
    await act(async () => opener().openDocument('Plan.kink'))
    // The same path in the other workspace opens (the file open there at launch).
    await switchTo('/B')
    await act(async () => editors.waiting.forEach((each) => each.mount()))
    expect(opened).toEqual([])
  })

  it('lets the latest open of a document decide: an agent opening it again counts for nothing', async () => {
    const { opener } = await mountOpener()
    editors.open.clear()
    await act(async () => opener().openDocument('Plan.kink'))
    await act(async () => opener().openDocument('Plan.kink', { by: 'agent' }))
    await act(async () => editors.waiting.forEach((each) => each.mount()))
    expect(opened).toEqual([])
    // The person's own open, once its editor opened it, counts.
    await act(async () => opener().openDocument('Plan.kink'))
    await act(async () => editors.waiting.at(-1)!.mount())
    expect(opened).toEqual(['ink'])
  })

  it('records a kit document only once its editor opened it, not one that could not be opened', async () => {
    const { opener, tabs } = await mountOpener()
    editors.open.clear()
    await act(async () => opener().openDocument('Plan.kink'))
    expect(tabs).toEqual(['Plan.kink'])
    expect(opened).toEqual([])
  })

  it('records nothing for a file shown without the person opening it (the last one open at launch)', async () => {
    const { opener, tabs } = await mountOpener()
    await act(async () => opener().applyWorkspaceDocument({ path: 'Plan.kink', format: 'ink' } as never))
    expect(tabs).toEqual(['Plan.kink'])
    expect(opened).toEqual([])
  })

  it('records nothing for a file an agent opens or makes', async () => {
    const { opener, tabs } = await mountOpener()
    await act(async () => opener().openDocument('Plan.kink', { by: 'agent' }))
    await act(async () => opener().openDocument('Receipt.scan', { by: 'agent' }))
    expect(tabs).toEqual(['Plan.kink', 'Receipt.scan'])
    expect(opened).toEqual([])
  })

  it('records a document the person made, like one they opened', async () => {
    const { opener, tabs } = await mountOpener()
    await act(async () => opener().applyWorkspaceDocument({ path: 'Plan.kink', format: 'ink' } as never, { by: 'person' }))
    expect(tabs).toEqual(['Plan.kink'])
    expect(opened).toEqual(['ink'])
  })
})
