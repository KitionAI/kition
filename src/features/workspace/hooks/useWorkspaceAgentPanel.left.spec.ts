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

function chat(id: number, own = `chat-${id}`): AgentSession {
  return { id, user_id: 1, chat_id: own, title: `Chat ${id}`, agent: 'claude', created_at: 1, updated_at: 1 }
}

/** Kition started on a workspace: the panel is there before the runtime listed the chats. */
async function start(rootPath = '/a') {
  const createNewAgentChat = vi.fn(async () => null)
  const refreshAgentSessions = vi.fn().mockResolvedValue(undefined)
  let shown: Options = {
    rootPath,
    agentSessions: [],
    agentSessionsListed: false,
    refreshAgentSessions,
    createNewAgentChat,
    openAgentSession: vi.fn().mockResolvedValue(undefined),
    pendingFocusedSessionId: null,
    clearPendingFocusedSessionId: vi.fn(),
    activeDocumentPath: '',
    followAgentOpenDocument: vi.fn(),
    agentSidebarWidth: 360,
  }
  root = createRoot(container)
  const render = (changes: Partial<Options> = {}) => act(async () => {
    shown = { ...shown, ...changes }
    root!.render(createElement(Harness, { options: shown }))
  })
  await render()
  return { render, createNewAgentChat, refreshAgentSessions, list: (...sessions: AgentSession[]) => render({ agentSessions: sessions, agentSessionsListed: true }) }
}

/** Kition was quit: nothing of the page stays but its storage. */
async function quit() {
  await act(async () => root?.unmount())
  root = null
  latest = null
}

const tabs = () => latest!.openSessions.map((session) => session.id)

beforeEach(() => {
  window.localStorage.clear()
  container = document.createElement('div')
  document.body.appendChild(container)
})

afterEach(async () => {
  await quit()
  container.remove()
})

describe('useWorkspaceAgentPanel after Kition was quit', () => {
  it('is open with the same chat and the same tabs, and makes no chat while the chats are not listed yet', async () => {
    const before = await start()
    await before.list(chat(1), chat(2), chat(3))
    await act(async () => latest!.setOpen(true))
    await act(async () => latest!.showSession(2))
    await act(async () => latest!.closeSessions([1]))
    await quit()

    const after = await start()
    expect(latest!.open).toBe(true)
    expect(latest!.emptyState).toBe('starting')
    expect(after.createNewAgentChat).not.toHaveBeenCalled()
    await after.list(chat(1), chat(2), chat(3))
    expect(latest!.activeSession?.id).toBe(2)
    expect(tabs()).toEqual([2, 3])
    expect(after.createNewAgentChat).not.toHaveBeenCalled()

    // A closed tab opened from the history stays open the next time.
    await act(async () => latest!.showSession(1))
    await act(async () => latest!.showSession(3))
    await quit()
    await (await start()).list(chat(1), chat(2), chat(3))
    expect(latest!.activeSession?.id).toBe(3)
    expect(tabs()).toEqual([1, 2, 3])
  })

  it('asks for the chats again until they are listed', async () => {
    await (await start()).list(chat(1))
    await act(async () => latest!.toggle())
    await quit()

    vi.useFakeTimers()
    try {
      const { refreshAgentSessions, list } = await start()
      expect(refreshAgentSessions).toHaveBeenCalledTimes(1)
      await act(async () => vi.advanceTimersByTime(6_000))
      expect(refreshAgentSessions).toHaveBeenCalledTimes(4)
      await list(chat(1))
      await act(async () => vi.advanceTimersByTime(6_000))
      expect(refreshAgentSessions).toHaveBeenCalledTimes(4)
      expect(latest!.activeSession?.id).toBe(1)
    } finally {
      vi.useRealTimers()
    }
  })

  it('stays closed when it was closed', async () => {
    await (await start()).list(chat(1))
    await act(async () => latest!.toggle())
    await act(async () => latest!.toggle())
    await quit()
    await (await start()).list(chat(1))
    expect(latest!.open).toBe(false)
  })

  it('keeps closed tabs by the chats\' own ids, which a database made anew numbers again', async () => {
    await (await start()).list(chat(1, 'harbour'), chat(2, 'lantern'))
    await act(async () => latest!.toggle())
    await act(async () => latest!.showSession(2))
    await act(async () => latest!.closeSessions([1]))
    await quit()
    await (await start()).list(chat(1, 'lantern'), chat(2, 'harbour'))
    expect(tabs()).toEqual([1])
  })

  it('is as each workspace was left', async () => {
    const { render, list } = await start('/a')
    await list(chat(1))
    await act(async () => latest!.toggle())
    await act(async () => latest!.toggle())
    await render({ rootPath: '/b', agentSessions: [], agentSessionsListed: false })
    await list(chat(5), chat(6))
    await act(async () => latest!.setOpen(true))
    await act(async () => latest!.closeSessions([5]))

    await render({ rootPath: '/a', agentSessions: [], agentSessionsListed: false })
    await list(chat(1))
    expect(latest!.open).toBe(false)
    await render({ rootPath: '/b', agentSessions: [], agentSessionsListed: false })
    await list(chat(5), chat(6))
    expect(latest!.open).toBe(true)
    expect(tabs()).toEqual([6])
  })
})
