import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { useWorkspaceAgentChatEntryPoints } from './useWorkspaceAgentChatEntryPoints'
import { useWorkspaceAgentPanel } from './useWorkspaceAgentPanel'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

type Options = Parameters<typeof useWorkspaceAgentPanel>[0]
type Api = ReturnType<typeof useWorkspaceAgentPanel>
type EntryPoints = ReturnType<typeof useWorkspaceAgentChatEntryPoints>

let container: HTMLDivElement
let root: Root | null = null
let latest: Api | null = null
let entryPoints: EntryPoints | null = null

/** The panel and the chat entry points, wired as `WorkspaceScreen` wires them. */
function Harness({ options, addAgentDocumentContext }: {
  options: Options
  addAgentDocumentContext: (sessionId: number, path: string) => void
}) {
  const panel = useWorkspaceAgentPanel(options)
  latest = panel
  entryPoints = useWorkspaceAgentChatEntryPoints({
    openPanel: () => {
      panel.setOpen(true)
      panel.setHistoryOpen(false)
    },
    activeSessionId: panel.activeSessionId,
    setActiveSessionId: panel.setActiveSessionId,
    startChat: panel.startChat,
    agentDrafts: {},
    addAgentDocumentContext,
    openDocument: vi.fn().mockResolvedValue(undefined),
  })
  return null
}

/** Mounts the panel on a workspace with no chats; a new chat is made only when `finish` is called. */
async function mount(overrides: Partial<Options> = {}) {
  const pending: Array<() => void> = []
  const createNewAgentChat = vi.fn(() => new Promise<any>((resolve) => {
    pending.push(() => resolve({ id: 89 + pending.length, title: 'New chat' }))
  }))
  const addAgentDocumentContext = vi.fn()
  const options: Options = {
    rootPath: '/test/issue-90',
    agentSessions: [],
    refreshAgentSessions: vi.fn().mockResolvedValue(undefined),
    createNewAgentChat,
    openAgentSession: vi.fn().mockResolvedValue(undefined),
    pendingFocusedSessionId: null,
    clearPendingFocusedSessionId: vi.fn(),
    activeDocumentPath: '',
    followAgentOpenDocument: vi.fn(),
    agentSidebarWidth: 360,
    ...overrides,
  }
  const render = (changes: Partial<Options>) => act(async () => root!.render(createElement(Harness, {
    options: { ...options, ...changes },
    addAgentDocumentContext,
  })))
  await render({})
  return {
    options,
    render,
    createNewAgentChat,
    addAgentDocumentContext,
    finish: () => act(async () => pending.forEach((resolve) => resolve())),
  }
}

beforeEach(() => {
  window.localStorage.clear()
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  latest = null
  entryPoints = null
  container.remove()
})

// Issue #90: the panel started its chats with the open document attached, so the chip kept it.
describe('useWorkspaceAgentPanel new chats (issue #90)', () => {
  it('issue #90: the first chat of an opened panel does not attach the open document', async () => {
    const { createNewAgentChat, finish } = await mount()
    await act(async () => latest!.setOpen(true))
    await finish()

    expect(createNewAgentChat).toHaveBeenCalledOnce()
    expect(createNewAgentChat).toHaveBeenCalledWith({ focusTab: true })
  })

  it('issue #90: New chat on a closed panel makes one chat, without the open document', async () => {
    const { createNewAgentChat, finish } = await mount()
    let created = false
    await act(async () => {
      void latest!.createChat().then(() => { created = true })
    })
    await finish()

    expect(created).toBe(true)
    expect(createNewAgentChat).toHaveBeenCalledOnce()
    expect(createNewAgentChat).toHaveBeenCalledWith({ focusTab: true })
  })

  it('issue #90: Add to chat on a closed panel makes one chat and attaches the node to it', async () => {
    const { createNewAgentChat, addAgentDocumentContext, finish } = await mount()
    const node = {
      type: 'file', path: 'Notes/Brief.md', name: 'Brief.md', title: 'Brief', parentPath: 'Notes', children: [],
    } as WorkspaceTreeNode
    let added: Promise<void> | null = null
    await act(async () => {
      added = entryPoints!.addNodeToChat(node)
    })
    await finish()
    await act(async () => added)

    expect(createNewAgentChat).toHaveBeenCalledOnce()
    expect(createNewAgentChat).toHaveBeenCalledWith({ focusTab: true })
    expect(addAgentDocumentContext).toHaveBeenCalledWith(90, 'Notes/Brief.md')
  })

  it('issue #90: a chat being made for one workspace is not given to the next one', async () => {
    // Each chat is made only when the test says so: the first is still being made after the switch.
    const made: Array<() => void> = []
    const createNewAgentChat = vi.fn(() => new Promise<any>((resolve) => {
      const id = 90 + made.length
      made.push(() => resolve({ id, title: 'New chat' }))
    }))
    const { render } = await mount({ createNewAgentChat })
    let first: Promise<unknown> | null = null
    let second: Promise<unknown> | null = null
    await act(async () => {
      first = latest!.startChat({ focusTab: true })
    })
    // The workspace changes while the first chat is still being made.
    await render({ createNewAgentChat, rootPath: '/test/issue-90-other' })
    await act(async () => {
      second = latest!.startChat({ focusTab: true })
    })

    expect(createNewAgentChat).toHaveBeenCalledTimes(2)
    await act(async () => made.forEach((resolve) => resolve()))
    expect(await first).toEqual(expect.objectContaining({ id: 90 }))
    expect(await second).toEqual(expect.objectContaining({ id: 91 }))
  })

  it('issue #90: the chats follow the open document while the panel is closed', async () => {
    const followAgentOpenDocument = vi.fn()
    const { render } = await mount({ activeDocumentPath: 'Draft.md', followAgentOpenDocument })
    await render({ activeDocumentPath: 'Docs/Other.md', followAgentOpenDocument })
    await render({ activeDocumentPath: '', followAgentOpenDocument })

    expect(latest!.open).toBe(false)
    expect(followAgentOpenDocument.mock.calls).toEqual([['Draft.md'], ['Docs/Other.md'], ['']])
  })
})

describe('useWorkspaceAgentPanel follows the chats', () => {
  afterEach(() => vi.useRealTimers())

  it('lists the chats again while it is open, every half a minute and when the window comes to the front', async () => {
    vi.useFakeTimers()
    const refreshAgentSessions = vi.fn().mockResolvedValue(undefined)
    await mount({ refreshAgentSessions, agentSessions: [{ id: 1, title: 'Launch plan' }] as any })
    vi.advanceTimersByTime(90_000)
    window.dispatchEvent(new Event('focus'))
    expect(refreshAgentSessions).not.toHaveBeenCalled()

    await act(async () => latest!.setOpen(true))
    expect(refreshAgentSessions).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(60_000)
    expect(refreshAgentSessions).toHaveBeenCalledTimes(3)
    window.dispatchEvent(new Event('focus'))
    expect(refreshAgentSessions).toHaveBeenCalledTimes(4)
    // Nobody asked for these, so one that fails says nothing.
    expect(refreshAgentSessions).toHaveBeenLastCalledWith(undefined, { silent: true })

    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
    vi.advanceTimersByTime(60_000)
    expect(refreshAgentSessions).toHaveBeenCalledTimes(4)
    hidden.mockRestore()

    await act(async () => latest!.setOpen(false))
    vi.advanceTimersByTime(60_000)
    expect(refreshAgentSessions).toHaveBeenCalledTimes(4)
  })
})
