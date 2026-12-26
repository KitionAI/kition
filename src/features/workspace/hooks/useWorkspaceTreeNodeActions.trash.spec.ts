/**
 * What the person is asked before a file or folder goes to the system Trash: every file that goes with
 * it, those the tree does not show included, and edits that are not saved.
 */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import * as desktop from '@/services/desktop'
import * as kits from '@/features/kits/public'
import { useWorkspaceTreeNodeActions } from './useWorkspaceTreeNodeActions'

const asked = vi.hoisted(() => ({ messages: [] as string[] }))

vi.mock('@/services/desktop', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/desktop')>()),
  countWorkspaceFolderFiles: vi.fn(),
  deleteWorkspaceDocument: vi.fn(async () => ({ root_path: 'root', items: [] })),
  deleteWorkspaceFolder: vi.fn(async () => ({ root_path: 'root', items: [] })),
}))
vi.mock('@/features/kits/public', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/features/kits/public')>()),
  openWithUnsavedEdits: vi.fn(() => false),
}))
vi.mock('@/features/workspace/lib/documentIdentity', () => ({ syncDocumentFileDeleted: vi.fn(async () => {}), syncDocumentFolderDeleted: vi.fn(async () => {}) }))
vi.mock('@kition/tessera/ui', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@kition/tessera/ui')>()),
  useConfirm: () => async ({ message }: { message: string }) => { asked.messages.push(message); return true },
}))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const report = { type: 'file', format: 'pdf', path: 'Report.pdf', filePath: 'Report.pdf', folderPath: 'Report', name: 'Report.pdf', title: 'Report', parentPath: '', children: [] } as unknown as WorkspaceTreeNode
const page = { type: 'file', format: 'markdown', path: 'Report/In.md', filePath: 'Report/In.md', name: 'In.md', title: 'In', parentPath: 'Report.pdf', children: [] } as unknown as WorkspaceTreeNode

let container: HTMLDivElement
let root: Root | null = null
let api: ReturnType<typeof useWorkspaceTreeNodeActions> | null = null
const setError = vi.fn()

function Surface() {
  api = useWorkspaceTreeNodeActions({
    activeDocumentPath: '', activeResourcePath: '', applyWorkspaceDocumentList: async () => {}, filterWorkspaceTabs: () => {}, refreshWorkspaceDocuments: async () => true,
    remapWorkspaceTabPaths: () => {}, rootPath: 'root', setActiveResourcePath: () => {}, setActiveWorkspaceTabId: () => {}, setAgentModifiedDocumentPaths: () => {},
    setError, setFeedback: () => {}, setSaving: () => {},
    treeState: { expandFolders: () => {}, flatTreeNodes: [report, page], updateTreeMetadata: () => {} },
  })
  return null
}

beforeEach(async () => {
  vi.clearAllMocks()
  asked.messages = []
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(Surface))
  })
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
})

it('names the folder that goes with a document, and every file it holds', async () => {
  vi.mocked(desktop.countWorkspaceFolderFiles).mockResolvedValue(3)
  await act(() => api!.deleteDocumentNode(report))
  expect(asked.messages).toEqual(['Move "Report" and the folder "Report" beside it, with its 3 files, to the system Trash? You can restore them from there.'])
  expect(desktop.deleteWorkspaceDocument).toHaveBeenCalledWith('Report.pdf', { withFolder: true })
})

it('calls them child pages when the tree shows them all, and leaves a folder there is none of', async () => {
  vi.mocked(desktop.countWorkspaceFolderFiles).mockResolvedValue(1)
  await act(() => api!.deleteDocumentNode(report))
  await act(() => api!.deleteDocumentNode({ ...report, folderPath: undefined }))
  expect(asked.messages[0]).toBe('Move "Report" and its 1 child page to the system Trash? You can restore it from there.')
  expect(desktop.deleteWorkspaceDocument).toHaveBeenLastCalledWith('Report.pdf', { withFolder: false })
})

it('moves nothing when what the folder holds cannot be told', async () => {
  vi.mocked(desktop.countWorkspaceFolderFiles).mockRejectedValue(new Error('Permission denied'))
  await act(() => api!.deleteDocumentNode(report))
  expect(asked.messages).toEqual([])
  expect(desktop.deleteWorkspaceDocument).not.toHaveBeenCalled()
  expect(setError).toHaveBeenCalledWith('Permission denied')
})

it('says that edits which are not saved are lost', async () => {
  vi.mocked(desktop.countWorkspaceFolderFiles).mockResolvedValue(0)
  vi.mocked(kits.openWithUnsavedEdits).mockReturnValueOnce(true)
  await act(() => api!.deleteDocumentNode(page))
  expect(asked.messages).toEqual(['Move "In" to the system Trash? You can restore it from there. Changes that are not saved are lost.'])
})
