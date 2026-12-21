import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/features/workspace/templates/documentCreation', () => ({
  createDocumentWorkspaceEntry: vi.fn(async ({ folder }: { folder?: string }) => ({ path: `${folder ? `${folder}/` : ''}Untitled.md`, format: 'markdown' })),
}))
vi.mock('@/services/desktop', () => ({ createWorkspaceFolder: vi.fn(), importWorkspaceFile: vi.fn() }))

import { useWorkspaceTreeCreateActions } from './useWorkspaceTreeCreateActions'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root | null = null

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
})

describe('a new note and Getting Started', () => {
  it("shows the note the person made as one they opened (it counts for \"open a file\" and its kind)", async () => {
    const applyWorkspaceDocument = vi.fn()
    let actions: ReturnType<typeof useWorkspaceTreeCreateActions> | null = null
    function Probe() {
      actions = useWorkspaceTreeCreateActions({
        activeDocumentPath: '',
        applyWorkspaceDocument,
        refreshWorkspaceDocuments: async () => true,
        rootPath: '/tmp/workspace',
        setError: () => undefined,
        setFeedback: () => undefined,
        setSaving: () => undefined,
        treeState: { expandFolders: () => undefined, openCreateFormatMenu: () => undefined, setCreateMenuOpen: () => undefined, setTreeItems: () => undefined },
      })
      return null
    }
    await act(async () => {
      root = createRoot(document.createElement('div'))
      root.render(createElement(Probe))
    })
    await act(async () => void (await actions!.createDocument('Notes')))
    expect(applyWorkspaceDocument).toHaveBeenCalledExactlyOnceWith({ path: 'Notes/Untitled.md', format: 'markdown' }, { by: 'person' })
  })
})
