import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktopState', () => ({ recordOpenedDocument: () => undefined }))
vi.mock('@/services/desktop', () => ({
  listWorkspaceDocuments: vi.fn(async () => ({ items: [] })),
  subscribeWorkspaceDocumentExternalChanges: () => () => undefined,
}))
vi.mock('@/lib/documentIndex', () => ({ noteWorkspaceFiles: () => undefined, pruneDocumentStoreOnOpen: async () => undefined }))
vi.mock('@/features/workspace/lib/workspacePersistence', () => ({ writeLastActiveDocumentPath: () => undefined }))
vi.mock('@/services/workspaceFormats', () => ({ inferWorkspaceItemFormat: () => 'markdown', kitForWorkspaceFormat: () => undefined }))

import { useWorkspaceFileOpener } from './useWorkspaceFileOpener'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

type Opener = ReturnType<typeof useWorkspaceFileOpener>
let container: HTMLDivElement
let root: Root | null = null

async function mount(rootPath: string) {
  const latest: { opener: Opener | null } = { opener: null }
  function Probe() {
    latest.opener = useWorkspaceFileOpener({
      files: [],
      rootPath,
      onError: () => undefined,
      onFeedback: () => undefined,
      onOpenFileViewerTab: () => undefined,
      setTreeItems: () => undefined,
    })
    return null
  }
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(Probe))
  })
  return () => latest.opener!
}

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  window.localStorage.clear()
})

describe('the recent files of a workspace', () => {
  it('puts each file the person opens, or a file shown in its tab, first, and keeps them for the next time', async () => {
    let opener = await mount('/w/a')
    expect(opener().recentPaths).toEqual([])
    await act(async () => opener().openDocument('Plan.md'))
    await act(async () => opener().applyWorkspaceDocument({ path: 'New.md', format: 'markdown' } as never))
    await act(async () => opener().openDocument('Plan.md'))
    expect(opener().recentPaths).toEqual(['Plan.md', 'New.md'])
    await act(async () => root?.unmount())
    container.remove()
    opener = await mount('/w/a')
    expect(opener().recentPaths).toEqual(['Plan.md', 'New.md'])
    await act(async () => root?.unmount())
    container.remove()
    opener = await mount('/w/b')
    expect(opener().recentPaths).toEqual([])
  })
})
