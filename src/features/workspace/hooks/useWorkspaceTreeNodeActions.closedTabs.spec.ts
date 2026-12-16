/**
 * With every tab closed, a sidebar action (a move, a drag, a rename, a duplicate) refreshes the
 * workspace list and opens at most the file it acted on. It never brings back the note whose tab
 * was closed, which is still the last active document and the tree's selected file.
 */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { writeLastActiveDocumentPath } from '@/features/workspace/lib/workspacePersistence'
import * as desktop from '@/services/desktop'
import { useWorkspaceTreeLoader } from './useWorkspaceTreeLoader'
import { useWorkspaceTreeNodeActions } from './useWorkspaceTreeNodeActions'

vi.mock('@/services/desktop', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/services/desktop')>()
  return {
    ...actual,
    listWorkspaceDocuments: vi.fn(),
    moveWorkspaceDocument: vi.fn(),
    readWorkspaceDocument: vi.fn(),
    writeWorkspaceDocument: vi.fn(),
  }
})

vi.mock('@/services/workspaceEditSessions', () => ({
  flushWorkspaceEditSessions: vi.fn(async () => {}),
}))

vi.mock('@/api/dataDocuments', () => ({
  deleteDataDocumentByPath: vi.fn(),
  renameDataDocumentByPath: vi.fn(async () => ({ renamed: true })),
}))

vi.mock('@/features/kits/public', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/features/kits/public')>()),
  openWithUnsavedEdits: vi.fn(() => false),
}))

vi.mock('@kition/tessera/ui', async (importOriginal) => ({ ...(await importOriginal<typeof import('@kition/tessera/ui')>()), useConfirm: () => async () => true }))
vi.mock('react-i18next', () => ({ useTranslation: () => ({ t: (key: string) => key }) }))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const ROOT = 'browser-local-workspace'
const CLOSED_NOTE = 'notes/Closed.md'

type Format = WorkspaceTreeNode['format']

function fileNode(path: string, format: Format): WorkspaceTreeNode {
  const name = path.split('/').pop()!
  const parentPath = path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : ''
  return { type: 'file', format, path, filePath: path, title: name.replace(/\.\w+$/, ''), name, virtual: false, parentPath, children: [] } as WorkspaceTreeNode
}

function folderNode(path: string): WorkspaceTreeNode {
  return { type: 'folder', path, title: path, name: path, virtual: false, parentPath: '', children: [] } as WorkspaceTreeNode
}

const nodes = [
  fileNode(CLOSED_NOTE, 'markdown'),
  fileNode('notes/Other.md', 'markdown'),
  fileNode('assets/logo.png', 'image'),
  fileNode('data/leads.ktable', 'table'),
  folderNode('archive'),
  folderNode('notes'),
]
const node = (path: string) => nodes.find((item) => item.path === path)!

let files: { path: string; format: Format }[] = []
let container: HTMLDivElement
let root: Root | null = null
let api: ReturnType<typeof useWorkspaceTreeNodeActions> | null = null
const apply = vi.fn()
const clear = vi.fn()
const setError = vi.fn()
const treeState = {
  rootPath: ROOT,
  setLoading: vi.fn(),
  setRecentWorkspacePaths: vi.fn(),
  setRootPath: vi.fn(),
  setTreeItems: vi.fn(),
}

/** The workspace after every tab was closed: the note stays selected and last active. */
function Surface() {
  const loader = useWorkspaceTreeLoader({
    activeDocumentPath: CLOSED_NOTE,
    applyWorkspaceDocument: apply,
    clearActiveDocumentSession: clear,
    setError,
    setFeedback: () => {},
    treeState,
  })
  api = useWorkspaceTreeNodeActions({
    activeDocumentPath: CLOSED_NOTE,
    activeResourcePath: CLOSED_NOTE,
    applyWorkspaceDocumentList: loader.applyWorkspaceDocumentList,
    filterWorkspaceTabs: () => {},
    refreshWorkspaceDocuments: loader.refreshWorkspaceDocuments,
    remapWorkspaceTabPaths: () => {},
    rootPath: ROOT,
    setActiveResourcePath: () => {},
    setActiveWorkspaceTabId: () => {},
    setAgentModifiedDocumentPaths: () => {},
    setError,
    setFeedback: () => {},
    setSaving: () => {},
    treeState: { expandFolders: () => {}, flatTreeNodes: nodes, updateTreeMetadata: () => {} },
  })
  return null
}

const opened = () => apply.mock.calls.map(([document]) => document.path)
const errors = () => setError.mock.calls.map(([message]) => message).filter(Boolean)

beforeEach(async () => {
  vi.clearAllMocks()
  localStorage.clear()
  files = nodes.filter((item) => item.type === 'file').map((item) => ({ path: item.path, format: item.format }))
  vi.mocked(desktop.listWorkspaceDocuments).mockImplementation(async () => ({
    root_path: ROOT,
    items: files.map((item) => ({ type: 'file', path: item.path, name: item.path.split('/').pop()!, format: item.format })),
  }) as never)
  vi.mocked(desktop.readWorkspaceDocument).mockImplementation(async (path) => ({ path, name: path, content: '# note' }) as never)
  vi.mocked(desktop.moveWorkspaceDocument).mockImplementation(async (request) => {
    const name = request.target_name || request.path.split('/').pop()!
    const folder = request.target_folder ?? (request.path.includes('/') ? request.path.slice(0, request.path.lastIndexOf('/')) : '')
    const path = folder ? `${folder}/${name}` : name
    files = files.map((item) => (item.path === request.path ? { ...item, path } : item))
    return { path, name, content: '' } as never
  })
  vi.mocked(desktop.writeWorkspaceDocument).mockImplementation(async (path, content) => {
    files = [...files, { path, format: 'markdown' }]
    return { path, name: path, content } as never
  })
  container = document.createElement('div')
  document.body.appendChild(container)
  // The workspace opens (and restores its document); then every tab is closed.
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(Surface))
  })
  writeLastActiveDocumentPath(CLOSED_NOTE)
  apply.mockClear()
  clear.mockClear()
  vi.mocked(desktop.readWorkspaceDocument).mockClear()
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
})

describe('sidebar actions with every tab closed', () => {
  it('moving an image into a folder opens nothing', async () => {
    await act(async () => { await api!.moveWorkspaceNodeToFolder(node('assets/logo.png'), node('archive')) })
    expect(errors()).toEqual([])
    expect(desktop.moveWorkspaceDocument).toHaveBeenCalledWith({ path: 'assets/logo.png', target_folder: 'archive' })
    expect(opened()).toEqual([])
    expect(desktop.readWorkspaceDocument).not.toHaveBeenCalled()
    expect(clear).not.toHaveBeenCalled()
  })

  it('dragging a kit file next to another file opens nothing', async () => {
    await act(async () => { await api!.dropWorkspaceNode('data/leads.ktable', 'notes/Other.md', 'after') })
    expect(errors()).toEqual([])
    expect(desktop.moveWorkspaceDocument).toHaveBeenCalledWith({ path: 'data/leads.ktable', target_folder: 'notes' })
    expect(opened()).toEqual([])
  })

  it('renaming a kit file opens nothing', async () => {
    await act(async () => { await api!.renameWorkspaceNode(node('data/leads.ktable'), 'customers') })
    expect(errors()).toEqual([])
    expect(desktop.moveWorkspaceDocument).toHaveBeenCalledWith({ path: 'data/leads.ktable', target_name: 'customers.ktable' })
    expect(opened()).toEqual([])
  })

  it('renaming an image opens nothing', async () => {
    await act(async () => { await api!.renameWorkspaceNode(node('assets/logo.png'), 'mark') })
    expect(errors()).toEqual([])
    expect(opened()).toEqual([])
  })

  it('duplicating a note opens the copy only', async () => {
    await act(async () => { await api!.duplicateDocumentNode(node('notes/Other.md')) })
    expect(errors()).toEqual([])
    expect(opened()).toEqual(['notes/Other copy.md'])
  })

  it('moving a note opens that note only', async () => {
    await act(async () => { await api!.moveWorkspaceNodeToFolder(node('notes/Other.md'), node('archive')) })
    expect(errors()).toEqual([])
    expect(opened()).toEqual(['archive/Other.md'])
  })
})
