import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession } from '@/api/agent'
import { useWorkspaceAgentPanel } from './useWorkspaceAgentPanel'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

type Options = Parameters<typeof useWorkspaceAgentPanel>[0]

let container: HTMLDivElement
let root: Root | null = null
let latest: ReturnType<typeof useWorkspaceAgentPanel> | null = null

function Harness({ options }: { options: Options }) {
  latest = useWorkspaceAgentPanel(options)
  return null
}

function chat(id: number): AgentSession {
  return { id, user_id: 1, title: 'Notes', agent: 'kition', created_at: 1, updated_at: 1 }
}

/** The panel of a workspace whose chats are `agentSessions`; `render` shows it with changes. */
async function mount(overrides: Partial<Options>) {
  const createNewAgentChat = vi.fn(async () => null)
  const options: Options = {
    rootPath: '/a',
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
  let shown = options
  const render = (changes: Partial<Options>) => act(async () => {
    shown = { ...shown, ...changes }
    root!.render(createElement(Harness, { options: shown }))
  })
  await render({})
  return { render, createNewAgentChat }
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
  container.remove()
})

describe('useWorkspaceAgentPanel first chat and deleted chats', () => {
  it('starts no chat in a workspace emptied by a delete waiting for Undo, and starts one in an empty workspace shown next', async () => {
    const { render, createNewAgentChat } = await mount({ agentSessions: [chat(1)] })
    await act(async () => latest!.setOpen(true))
    // The only chat of A is deleted: hidden while its Undo lasts.
    await render({ agentSessions: [], deletingChats: 1 })
    expect(createNewAgentChat).not.toHaveBeenCalled()

    // B, with no chats, opens with the panel still open.
    await render({ rootPath: '/b', agentSessions: [], deletingChats: 0 })
    expect(createNewAgentChat).toHaveBeenCalledOnce()
    expect(createNewAgentChat).toHaveBeenCalledWith({ focusTab: true })
  })
})

describe('useWorkspaceAgentPanel opened with every chat closed', () => {
  it('brings the last chat back when the panel is opened from Ask Agent or the empty home', async () => {
    const { createNewAgentChat } = await mount({ agentSessions: [chat(1)] })
    await act(async () => latest!.toggle())
    expect(latest!.activeSession?.id).toBe(1)
    await act(async () => latest!.closeSessions([1]))
    expect(latest!.open).toBe(false)

    await act(async () => latest!.setOpen(true))
    expect(latest!.activeSession?.id).toBe(1)
    expect(createNewAgentChat).not.toHaveBeenCalled()
  })

  it('brings back the chat closed last, not the first one listed', async () => {
    await mount({ agentSessions: [chat(1), chat(2)] })
    await act(async () => latest!.setOpen(true))
    await act(async () => latest!.showSession(2))
    await act(async () => latest!.closeSessions([1]))
    await act(async () => latest!.closeSessions([2]))
    expect(latest!.open).toBe(false)

    await act(async () => latest!.setOpen(true))
    expect(latest!.activeSession?.id).toBe(2)
    expect(latest!.openSessions.map((session) => session.id)).toEqual([2])
  })

  it('leaves the closed chats closed when the panel opens for a new chat', async () => {
    const createNewAgentChat = vi.fn(() => new Promise<any>(() => {}))
    await mount({ agentSessions: [chat(1)], createNewAgentChat })
    await act(async () => latest!.toggle())
    await act(async () => latest!.closeSessions([1]))

    await act(async () => { void latest!.createChat() })
    expect(latest!.openSessions).toEqual([])
    expect(latest!.emptyState).toBe('starting')
  })

  it('does not replace the chat deleted while the panel is open with a closed one', async () => {
    const { render, createNewAgentChat } = await mount({ agentSessions: [chat(1), chat(2)] })
    await act(async () => latest!.setOpen(true))
    await act(async () => latest!.closeSessions([2]))
    await render({ agentSessions: [chat(2)], deletingChats: 1 })
    expect(latest!.activeSession).toBeNull()
    expect(latest!.emptyState).toBe('none')
    expect(createNewAgentChat).not.toHaveBeenCalled()
  })
})

describe('useWorkspaceAgentPanel says why it shows no chat', () => {
  it('says a chat is being made, that it failed, and tries again when asked or when opened again', async () => {
    const made: Array<(session: AgentSession | null) => void> = []
    const createNewAgentChat = vi.fn(() => new Promise<AgentSession | null>((resolve) => { made.push(resolve) }))
    await mount({ createNewAgentChat })
    await act(async () => latest!.setOpen(true))
    expect(latest!.emptyState).toBe('starting')
    await act(async () => made[0](null))
    expect(latest!.emptyState).toBe('failed')

    await act(async () => { void latest!.createChat() })
    expect(latest!.emptyState).toBe('starting')
    await act(async () => made[1](null))
    expect(latest!.emptyState).toBe('failed')

    await act(async () => latest!.setOpen(false))
    await act(async () => latest!.setOpen(true))
    expect(createNewAgentChat).toHaveBeenCalledTimes(3)
    expect(latest!.emptyState).toBe('starting')
    await act(async () => made[2](chat(5)))
    expect(latest!.emptyState).toBe('none')
  })

  it('says nothing of a chat that could not be made for the workspace left', async () => {
    const made: Array<(session: AgentSession | null) => void> = []
    const createNewAgentChat = vi.fn(() => new Promise<AgentSession | null>((resolve) => { made.push(resolve) }))
    const { render } = await mount({ createNewAgentChat })
    await act(async () => latest!.setOpen(true))
    await render({ rootPath: '/b' })
    await act(async () => made[0](null))
    expect(latest!.emptyState).toBe('starting')
  })
})
