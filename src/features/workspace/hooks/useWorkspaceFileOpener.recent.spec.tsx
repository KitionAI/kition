import { act, createElement, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { WorkspaceDocument, WorkspaceDocumentListResponse } from '@/services/desktop'

const desktop = vi.hoisted(() => ({ list: vi.fn(), read: vi.fn() }))

vi.mock('@/services/desktopState', () => ({ recordOpenedDocument: () => undefined }))
vi.mock('@/services/desktop', () => ({
  listWorkspaceDocuments: desktop.list,
  readWorkspaceDocument: desktop.read,
  chooseWorkspaceFolder: vi.fn(),
  isDesktopRuntime: () => false,
  revealWorkspaceFolder: vi.fn(),
  setWorkspaceFolder: vi.fn(),
  subscribeWorkspaceDocumentExternalChanges: () => () => undefined,
}))
vi.mock('@/lib/documentIndex', () => ({ noteWorkspaceFiles: () => undefined, pruneDocumentStoreOnOpen: async () => undefined }))
vi.mock('@/features/workspace/lib/workspacePersistence', () => ({
  getWorkspaceDisplayName: (path: string) => path,
  readLastActiveDocumentPath: () => '',
  rememberRecentWorkspacePath: () => [],
  writeLastActiveDocumentPath: () => undefined,
}))
vi.mock('@/services/workspaceFormats', () => ({ inferWorkspaceItemFormat: () => 'markdown', kitForWorkspaceFormat: () => undefined }))

import { readRecentFiles } from '@/features/workspace/lib/recentFiles'
import { useWorkspaceFileOpener } from './useWorkspaceFileOpener'
import { useWorkspaceTreeLoader } from './useWorkspaceTreeLoader'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

type Opener = ReturnType<typeof useWorkspaceFileOpener>
let container: HTMLDivElement
let root: Root | null = null

function listing(rootPath: string, paths: string[]): WorkspaceDocumentListResponse {
  return { root_path: rootPath, items: paths.map((path) => ({ type: 'file', path, name: path.replace(/\.md$/, ''), format: 'markdown' })) }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}

/** The workspace screen's file opener and tree loader, sharing its root as the screen does. */
async function mountWorkspace() {
  const latest: { opener: Opener | null; rootPath: string } = { opener: null, rootPath: '' }
  function Workspace() {
    const [rootPath, setRootPath] = useState('')
    const [activePath, setActivePath] = useState('')
    const opener = useWorkspaceFileOpener({
      files: [],
      rootPath,
      onError: () => undefined,
      onFeedback: () => undefined,
      onOpenFileViewerTab: (path) => setActivePath(path),
      setTreeItems: () => undefined,
    })
    useWorkspaceTreeLoader({
      activeDocumentPath: activePath,
      applyWorkspaceDocument: opener.applyWorkspaceDocument,
      clearActiveDocumentSession: () => undefined,
      setError: () => undefined,
      setFeedback: () => undefined,
      treeState: { rootPath, setLoading: () => undefined, setRecentWorkspacePaths: () => undefined, setRootPath, setTreeItems: () => undefined },
    })
    latest.opener = opener
    latest.rootPath = rootPath
    return null
  }
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(Workspace))
  })
  return latest
}

async function reload(preferredPath: string, options: { treeOnly?: boolean } = {}) {
  await act(async () => {
    window.dispatchEvent(new CustomEvent('kition:workspace-reload', { detail: { preferredPath, ...options } }))
  })
}

beforeEach(() => {
  desktop.list.mockReset().mockResolvedValue(listing('/w/a', []))
  desktop.read.mockReset()
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  window.localStorage.clear()
})

describe('the recent files of a workspace', () => {
  it('puts each file the person opens, or a file shown in its tab, first, and keeps them for the next time', async () => {
    let workspace = await mountWorkspace()
    expect(workspace.rootPath).toBe('/w/a')
    expect(workspace.opener?.recentPaths).toEqual([])
    await act(async () => workspace.opener?.openDocument('Plan.md'))
    await act(async () => workspace.opener?.applyWorkspaceDocument({ path: 'New.md', format: 'markdown' } as never))
    await act(async () => workspace.opener?.openDocument('Plan.md'))
    expect(workspace.opener?.recentPaths).toEqual(['Plan.md', 'New.md'])
    await act(async () => root?.unmount())
    container.remove()
    workspace = await mountWorkspace()
    expect(workspace.opener?.recentPaths).toEqual(['Plan.md', 'New.md'])
  })

  it('records the document of a workspace switched to in place under that workspace, also when its read ends after the switch', async () => {
    const workspace = await mountWorkspace()
    await act(async () => workspace.opener?.openDocument('Plan.md'))
    const read = deferred<WorkspaceDocument>()
    desktop.read.mockReturnValueOnce(read.promise)
    desktop.list.mockResolvedValueOnce(listing('/w/b', ['Notes.md']))
    await reload('Notes.md')
    // The list switched the window to workspace B; its document is still being read.
    expect(workspace.rootPath).toBe('/w/b')
    expect(workspace.opener?.recentPaths).toEqual([])
    await act(async () => read.resolve({ path: 'Notes.md', name: 'Notes', content: '' } as WorkspaceDocument))
    expect(readRecentFiles('/w/b')).toEqual(['Notes.md'])
    expect(readRecentFiles('/w/a')).toEqual(['Plan.md'])
    expect(workspace.opener?.recentPaths).toEqual(['Notes.md'])
  })

  it("drops a read that ends after another workspace was listed: its document belongs to the one before", async () => {
    const workspace = await mountWorkspace()
    const slow = deferred<WorkspaceDocument>()
    desktop.read.mockReturnValueOnce(slow.promise)
    desktop.list.mockResolvedValueOnce(listing('/w/b', ['Notes.md']))
    await reload('Notes.md')
    desktop.read.mockResolvedValueOnce({ path: 'Draft.md', name: 'Draft', content: '' } as WorkspaceDocument)
    desktop.list.mockResolvedValueOnce(listing('/w/c', ['Draft.md']))
    await reload('Draft.md')
    expect(workspace.rootPath).toBe('/w/c')
    await act(async () => slow.resolve({ path: 'Notes.md', name: 'Notes', content: '' } as WorkspaceDocument))
    expect(readRecentFiles('/w/b')).toEqual([])
    expect(readRecentFiles('/w/c')).toEqual(['Draft.md'])
    expect(workspace.opener?.recentPaths).toEqual(['Draft.md'])
  })

  it('drops a read that ends after a tree-only refresh listed another workspace', async () => {
    const workspace = await mountWorkspace()
    const slow = deferred<WorkspaceDocument>()
    desktop.read.mockReturnValueOnce(slow.promise)
    desktop.list.mockResolvedValueOnce(listing('/w/b', ['Notes.md']))
    await reload('Notes.md')
    desktop.list.mockResolvedValueOnce(listing('/w/c', ['Draft.md']))
    await reload('', { treeOnly: true })
    expect(workspace.rootPath).toBe('/w/c')
    await act(async () => slow.resolve({ path: 'Notes.md', name: 'Notes', content: '' } as WorkspaceDocument))
    expect(readRecentFiles('/w/b')).toEqual([])
    expect(readRecentFiles('/w/c')).toEqual([])
    expect(workspace.opener?.recentPaths).toEqual([])
  })
})
