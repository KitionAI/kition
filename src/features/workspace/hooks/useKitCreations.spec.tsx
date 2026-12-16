import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { WorkspaceDocumentListResponse } from '@/services/desktop'
import { writeLastActiveDocumentPath } from '@/features/workspace/lib/workspacePersistence'
import { useKitCreations, type KitCreationSource } from './useKitCreations'
import { useWorkspaceTreeLoader } from './useWorkspaceTreeLoader'

const desktop = vi.hoisted(() => ({ list: vi.fn(), read: vi.fn() }))
vi.mock('@/services/desktop', () => ({
  listWorkspaceDocuments: desktop.list,
  readWorkspaceDocument: desktop.read,
  chooseWorkspaceFolder: vi.fn(),
  isDesktopRuntime: () => false,
  revealWorkspaceFolder: vi.fn(),
  setWorkspaceFolder: vi.fn(),
}))
const kits = vi.hoisted(() => ({ createKitFile: vi.fn() }))
vi.mock('@/features/kits/public', () => ({ KITION_KIT_HOST: {}, createKitFile: kits.createKitFile }))
vi.mock('../components/kits/kitEditors', () => ({
  creatableKits: () => [{
    name: 'table',
    icon: 'table',
    engine: { kitId: 'kit.table' },
    create: { id: 'table', label: 'createMenu.format.table', group: 'office', extension: 'ktable', baseName: 'Untitled table', size: { width: 0, height: 0 } },
  }],
}))
vi.mock('react-i18next', () => ({ useTranslation: () => ({ t: (key: string) => key }) }))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const note = 'Untitled note 3.md'
const table = 'Untitled table.ktable'
const before: WorkspaceDocumentListResponse = {
  root_path: '/workspace',
  items: [{ type: 'file', path: note, name: 'Untitled note 3', format: 'markdown' }],
}
const after: WorkspaceDocumentListResponse = {
  root_path: '/workspace',
  items: [...before.items, { type: 'file', path: table, name: 'Untitled table', format: 'table' }],
}

const applyWorkspaceDocument = vi.fn()
const openPath = vi.fn()
const treeState = {
  rootPath: '/workspace',
  setLoading: vi.fn(),
  setRecentWorkspacePaths: vi.fn(),
  setRootPath: vi.fn(),
  setTreeItems: vi.fn(),
}
let creations: KitCreationSource[] = []
let root: Root
let container: HTMLDivElement

/** The workspace with every tab closed (no active document), as WorkspaceScreen wires the two hooks. */
function Workspace() {
  const { refreshWorkspaceDocuments } = useWorkspaceTreeLoader({
    activeDocumentPath: '',
    applyWorkspaceDocument,
    clearActiveDocumentSession: vi.fn(),
    setError: vi.fn(),
    setFeedback: vi.fn(),
    treeState,
  })
  creations = useKitCreations({ refreshWorkspaceDocuments, openPath, onError: vi.fn() })
  return null
}

beforeEach(async () => {
  vi.resetAllMocks()
  localStorage.clear()
  desktop.list.mockResolvedValue(before)
  desktop.read.mockImplementation(async (path: string) => ({ path, name: path, content: '' }))
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
  await act(async () => root.render(createElement(Workspace)))
  vi.clearAllMocks()
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
})

describe('useKitCreations', () => {
  it('opens only the new file, not the note whose tab was closed before', async () => {
    // A note was the last document open; then every tab was closed.
    writeLastActiveDocumentPath(note)
    desktop.list.mockResolvedValueOnce(before).mockResolvedValue(after)
    kits.createKitFile.mockResolvedValue(undefined)

    await act(async () => creations.find((kit) => kit.id === 'table')!.create(''))

    expect(kits.createKitFile).toHaveBeenCalledOnce()
    expect(treeState.setTreeItems).toHaveBeenCalledWith(after.items)
    expect(openPath).toHaveBeenCalledExactlyOnceWith(table)
    expect(desktop.read).not.toHaveBeenCalledWith(note)
    expect(applyWorkspaceDocument).not.toHaveBeenCalled()
  })
})
