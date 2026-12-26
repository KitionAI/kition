import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/features/workspace/templates/documentCreation', () => ({
  createDocumentWorkspaceEntry: vi.fn(async ({ folder }: { folder?: string }) => ({ path: `${folder ? `${folder}/` : ''}Untitled.md`, format: 'markdown' })),
}))
const { warnDataLeft, warnLinkedAside } = vi.hoisted(() => ({ warnDataLeft: vi.fn(), warnLinkedAside: vi.fn() }))
vi.mock('@/features/kits/public', () => ({ warnDataLeft, warnLinkedAside }))
vi.mock('@/services/desktop', () => ({
  createWorkspaceFolder: vi.fn(),
  importWorkspaceFile: vi.fn(),
  importWorkspaceFileContent: vi.fn(async () => ({ imported_path: 'films/Cut.kfilm', aside: ['films/Cut files/a.mov'] })),
}))

import { importWorkspaceFileContent } from '@/services/desktop'
import { useWorkspaceTreeCreateActions } from './useWorkspaceTreeCreateActions'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root | null = null

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
})

async function createActions(applyWorkspaceDocument = vi.fn()) {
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
  return actions!
}

it('says which files a sent copy links went into a folder beside it', async () => {
  const actions = await createActions()
  await act(async () => void (await actions.importBrowserFiles([new File(['x'], 'Cut.kfilm')], 'films')))
  expect(warnLinkedAside).toHaveBeenCalledExactlyOnceWith('films/Cut.kfilm', ['films/Cut files/a.mov'], expect.any(Function))
})

it('says that the comments and versions a sent copy carried did not come in', async () => {
  const actions = await createActions()
  const importing = () => act(async () => void (await actions.importBrowserFiles([new File(['x'], 'Plan.zip')], '')))
  await importing()
  expect(warnDataLeft).not.toHaveBeenCalled()
  vi.mocked(importWorkspaceFileContent).mockResolvedValueOnce({ imported_path: 'Plan.md', incomplete: true } as Awaited<ReturnType<typeof importWorkspaceFileContent>>)
  await importing()
  expect(warnDataLeft).toHaveBeenCalledExactlyOnceWith('Plan.md', expect.any(Function))
})

describe('a new note and Getting Started', () => {
  it("shows the note the person made as one they opened (it counts for \"open a file\" and its kind)", async () => {
    const applyWorkspaceDocument = vi.fn()
    const actions = await createActions(applyWorkspaceDocument)
    await act(async () => void (await actions.createDocument('Notes')))
    expect(applyWorkspaceDocument).toHaveBeenCalledExactlyOnceWith({ path: 'Notes/Untitled.md', format: 'markdown' }, { by: 'person' })
  })
})
