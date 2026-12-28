import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

import type { UnsavedCloseChoice, UnsavedCloseScope } from '@/features/workspace/components/UnsavedCloseDialog'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import { useWorkspaceTabControllers } from './useWorkspaceTabControllers'

const kits = vi.hoisted(() => ({ unsaved: new Set<string>(), saves: [] as string[], saved: true, forgotten: [] as string[], beforeClose: [] as string[], hookRuns: true }))
vi.mock('@/features/kits/public', () => ({
  openWithUnsavedEdits: (path: string) => kits.unsaved.has(path),
  saveOpenEditor: async (path: string) => {
    kits.saves.push(path)
    return kits.saved
  },
  saveUntitledDocument: async (id: string) => {
    kits.saves.push(`untitled:${id}`)
    return kits.saved
  },
  forgetUntitledDocument: (id: string) => kits.forgotten.push(id),
  // A document a kit made always has something to lose; a file from outside the workspace only with unsaved edits.
  untitledHasEdits: (id: string) => !id.startsWith('external-') || kits.unsaved.has(id),
  runBeforeClose: async (path: string) => {
    kits.beforeClose.push(path)
    return kits.hookRuns
  },
  UNTITLED_OPEN_EVENT: 'kition:workspace:open-untitled',
  UNTITLED_SAVED_EVENT: 'kition:workspace:untitled-saved',
}))

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean })
  .IS_REACT_ACT_ENVIRONMENT = true

const FILE: WorkspaceTab = { id: 'file-viewer:Notes.md', type: 'file-viewer', title: 'Notes', path: 'Notes.md', format: 'markdown' }

let container: HTMLDivElement | null = null
let root: Root | null = null
let api: ReturnType<typeof useWorkspaceTabControllers> | null = null

const UNTITLED: WorkspaceTab = { id: 'untitled:u1', type: 'untitled', title: 'Pages 2-3', untitledId: 'u1', name: 'Pages 2-3.pdf', format: 'pdf' }

function Surface({ tabs, closeWorkspaceTab, askUnsavedClose, upsertWorkspaceTab, openDocument }: {
  tabs: WorkspaceTab[]
  closeWorkspaceTab: (tabId: string) => void
  askUnsavedClose: (scope: UnsavedCloseScope) => Promise<UnsavedCloseChoice>
  upsertWorkspaceTab: (tab: WorkspaceTab) => void
  openDocument: (path: string) => Promise<void>
}) {
  api = useWorkspaceTabControllers({
    workspaceTabs: tabs,
    activeWorkspaceTabId: tabs[0]?.id ?? '',
    closeWorkspaceTab,
    upsertWorkspaceTab,
    openDocument,
    askUnsavedClose,
  })
  return null
}

async function mount(tabs: WorkspaceTab[], choice: UnsavedCloseChoice = 'cancel') {
  const closeWorkspaceTab = vi.fn()
  const askUnsavedClose = vi.fn(async () => choice)
  const upsertWorkspaceTab = vi.fn()
  const openDocument = vi.fn(async () => {})
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container!)
    root.render(createElement(Surface, { tabs, closeWorkspaceTab, askUnsavedClose, upsertWorkspaceTab, openDocument }))
  })
  return { closeWorkspaceTab, askUnsavedClose, upsertWorkspaceTab, openDocument }
}

afterEach(async () => {
  kits.unsaved.clear()
  kits.saves.length = 0
  kits.saved = true
  kits.forgotten.length = 0
  kits.beforeClose.length = 0
  kits.hookRuns = true
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  container = null
})

describe('useWorkspaceTabControllers', () => {
  it("runs the kit's command before its document closes, keeps the tab when it fails, and skips it when the edits are dropped", async () => {
    const first = await mount([FILE])
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(kits.beforeClose).toEqual([FILE.path])
    expect(first.closeWorkspaceTab).toHaveBeenCalledWith(FILE.id)
    await act(async () => root?.unmount())
    kits.hookRuns = false
    const second = await mount([FILE])
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(second.closeWorkspaceTab).not.toHaveBeenCalled()
    await act(async () => root?.unmount())
    kits.beforeClose.length = 0
    kits.unsaved.add(FILE.path)
    const third = await mount([FILE], 'discard')
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(kits.beforeClose).toEqual([])
    expect(third.closeWorkspaceTab).toHaveBeenCalledWith(FILE.id)
  })

  it('opens a document a kit made in a tab of its own, and the saved file in its place (KitFiles 1.2 FA19)', async () => {
    const { upsertWorkspaceTab, openDocument, closeWorkspaceTab } = await mount([UNTITLED])
    await act(async () => {
      window.dispatchEvent(new CustomEvent('kition:workspace:open-untitled', { detail: { id: 'u2', name: 'Out.png', format: 'image' } }))
    })
    expect(upsertWorkspaceTab).toHaveBeenCalledWith({ id: 'untitled:u2', type: 'untitled', title: 'Out', untitledId: 'u2', name: 'Out.png', format: 'image' })
    await act(async () => {
      window.dispatchEvent(new CustomEvent('kition:workspace:untitled-saved', { detail: { id: 'u1', path: 'exports/Pages 2-3.pdf' } }))
    })
    expect(openDocument).toHaveBeenCalledWith('exports/Pages 2-3.pdf')
    expect(closeWorkspaceTab).toHaveBeenCalledWith(UNTITLED.id)
    expect(kits.forgotten).toEqual(['u1'])
  })

  it('asks before closing a document a kit made, and keeps it when its save chose no place', async () => {
    kits.saved = false
    const { closeWorkspaceTab, askUnsavedClose } = await mount([UNTITLED], 'save')
    await act(async () => api!.handleCloseWorkspaceTabById(UNTITLED.id))
    expect(askUnsavedClose).toHaveBeenCalledWith({ kind: 'tab', names: ['Pages 2-3'] })
    expect(kits.saves).toEqual(['untitled:u1'])
    expect(closeWorkspaceTab).not.toHaveBeenCalled()
  })

  it("closes a document a kit made when the person doesn't save it, and forgets its bytes", async () => {
    const { closeWorkspaceTab } = await mount([UNTITLED], 'discard')
    await act(async () => api!.handleCloseWorkspaceTabById(UNTITLED.id))
    expect(closeWorkspaceTab).toHaveBeenCalledWith(UNTITLED.id)
    expect(kits.forgotten).toEqual(['u1'])
  })

  it('closes the tab of a file from outside the workspace without asking when it has no unsaved edits', async () => {
    const outside: WorkspaceTab = { id: 'untitled:external-t1', type: 'untitled', title: 'Room', untitledId: 'external-t1', name: 'Room.kscene', format: 'scene' }
    const clean = await mount([outside])
    await act(async () => api!.handleCloseWorkspaceTabById(outside.id))
    expect(clean.askUnsavedClose).not.toHaveBeenCalled()
    expect(clean.closeWorkspaceTab).toHaveBeenCalledWith(outside.id)
    expect(kits.forgotten).toEqual(['external-t1'])
    await act(async () => root?.unmount())
    kits.unsaved.add('external-t1')
    const edited = await mount([outside], 'save')
    await act(async () => api!.handleCloseWorkspaceTabById(outside.id))
    expect(edited.askUnsavedClose).toHaveBeenCalledWith({ kind: 'tab', names: ['Room'] })
    expect(kits.saves).toEqual(['untitled:external-t1'])
    expect(edited.closeWorkspaceTab).toHaveBeenCalledWith(outside.id)
  })

  it('closes a kit tab without unsaved edits without asking', async () => {
    const { closeWorkspaceTab, askUnsavedClose } = await mount([FILE])
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(askUnsavedClose).not.toHaveBeenCalled()
    expect(closeWorkspaceTab).toHaveBeenCalledWith(FILE.id)
  })

  it('keeps a kit tab with unsaved edits open when the person cancels', async () => {
    kits.unsaved.add(FILE.path)
    const { closeWorkspaceTab, askUnsavedClose } = await mount([FILE], 'cancel')
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(askUnsavedClose).toHaveBeenCalledWith({ kind: 'tab', names: ['Notes'] })
    expect(kits.saves).toEqual([])
    expect(closeWorkspaceTab).not.toHaveBeenCalled()
  })

  it('saves a kit tab with unsaved edits before closing it, and keeps it open when the save fails', async () => {
    kits.unsaved.add(FILE.path)
    const { closeWorkspaceTab } = await mount([FILE], 'save')
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(kits.saves).toEqual([FILE.path])
    expect(closeWorkspaceTab).toHaveBeenCalledWith(FILE.id)

    kits.saved = false
    closeWorkspaceTab.mockClear()
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(closeWorkspaceTab).not.toHaveBeenCalled()
  })

  it('closes a kit tab without saving when the person chooses not to save', async () => {
    kits.unsaved.add(FILE.path)
    const { closeWorkspaceTab } = await mount([FILE], 'discard')
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    expect(kits.saves).toEqual([])
    expect(closeWorkspaceTab).toHaveBeenCalledWith(FILE.id)
  })
})

// regressions/issue-agent-opens-a-read-file
describe('an agent beside the person', () => {
  it("hears which file's tab the person closed, and opens its own files apart from the person's", async () => {
    const notePersonClosed = vi.fn()
    const showTabForAgent = vi.fn()
    const upsertWorkspaceTab = vi.fn()
    const closeWorkspaceTab = vi.fn()
    function WithAgent() {
      api = useWorkspaceTabControllers({
        workspaceTabs: [FILE, UNTITLED],
        activeWorkspaceTabId: FILE.id,
        closeWorkspaceTab,
        notePersonClosed,
        showTabForAgent,
        upsertWorkspaceTab,
        openDocument: async () => {},
        askUnsavedClose: async () => 'discard',
      })
      return null
    }
    container = document.createElement('div')
    root = createRoot(container)
    await act(async () => root!.render(createElement(WithAgent)))
    await act(async () => api!.handleCloseWorkspaceTabById(FILE.id))
    await act(async () => api!.handleCloseWorkspaceTabById(UNTITLED.id))
    expect(closeWorkspaceTab).toHaveBeenCalledTimes(2)
    expect(notePersonClosed.mock.calls).toEqual([['Notes.md']])

    act(() => api!.openFileViewerTab('Old.md', 'markdown', { unseen: true }))
    expect(showTabForAgent).toHaveBeenCalledWith({ id: 'file-viewer:Old.md', type: 'file-viewer', title: 'Old', path: 'Old.md', format: 'markdown' }, { unseen: true })
    expect(upsertWorkspaceTab).not.toHaveBeenCalled()
    act(() => api!.openFileViewerTab('Old.md', 'markdown'))
    expect(upsertWorkspaceTab).toHaveBeenCalledTimes(1)
    expect(showTabForAgent).toHaveBeenCalledTimes(1)
  })
})
