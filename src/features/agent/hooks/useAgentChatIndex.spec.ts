import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  listAgentSessionEvents: vi.fn(),
  info: vi.fn(),
  dismiss: vi.fn(),
}))

vi.mock('@/api/agent', () => ({ listAgentSessionEvents: mocks.listAgentSessionEvents }))
vi.mock('@/lib/notify', () => ({ notify: { info: mocks.info, dismiss: mocks.dismiss } }))

import type { AgentSession } from '@/api/agent'
import type { AgentSessionView, AgentTurnView } from '@/features/agent/lib/agentSessionView'
import { readAgentChatIndexForWorkspace } from '@/features/agent/lib/agentChatIndex'
import { AGENT_CHAT_UNDO_MS, useAgentChatIndex, type AgentChatIndex } from './useAgentChatIndex'

type Options = Parameters<typeof useAgentChatIndex>[0]

function session(id: number, title = 'New chat'): AgentSession {
  return { id, user_id: 1, title, agent: 'kition', created_at: 1, updated_at: 1 }
}

function viewWith(userText: string, reply = ''): AgentSessionView {
  const turn = {
    turn: 1, startedAt: 1, source: 'user', userText, userImages: [], steps: [], toolRuns: [], deliverables: [], retries: [], reply,
  } satisfies AgentTurnView
  return { cursor: 3, turns: [turn], live: null, running: false }
}

let container: HTMLDivElement
let root: Root
let index: AgentChatIndex

function Probe(props: Options) {
  index = useAgentChatIndex(props)
  return null
}

function render(props: Partial<Options> = {}) {
  const options: Options = {
    rootPath: '/ws',
    sessions: [],
    views: {},
    pendingUserText: {},
    deleteChat: vi.fn(async () => true),
    ...props,
  }
  act(() => root.render(createElement(Probe, options)))
  return options
}

beforeEach(() => {
  window.localStorage.clear()
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.useRealTimers()
})

describe('useAgentChatIndex titles', () => {
  it('titles a new chat from its first message as soon as it is sent, and keeps the title', () => {
    const chat = session(5)
    render({ sessions: [chat] })
    expect(index.titleOf(chat)).toBe('')

    render({ sessions: [chat], pendingUserText: { 5: 'Summarize @{Docs/Q3 plan.kdoc} for the board' } })
    expect(index.titleOf(chat)).toBe('Summarize Q3 plan.kdoc for the board')

    // Later messages and the runtime's own title after the reply do not replace it.
    render({ sessions: [session(5, 'Board summary')], views: { 5: viewWith('Summarize @{Docs/Q3 plan.kdoc} for the board') }, pendingUserText: { 5: 'And shorter' } })
    expect(index.titleOf(chat)).toBe('Summarize Q3 plan.kdoc for the board')
    expect(readAgentChatIndexForWorkspace('/ws')).toEqual({ 5: { title: 'Summarize Q3 plan.kdoc for the board' } })
  })

  it('leaves a chat the runtime named before alone', () => {
    const chat = session(6, 'Older chat')
    render({ sessions: [chat], views: { 6: viewWith('Something else entirely') } })
    expect(index.titleOf(chat)).toBe('Older chat')
    expect(readAgentChatIndexForWorkspace('/ws')).toEqual({})
  })

  it('renames and pins a chat on this computer, per workspace', () => {
    const chat = session(7, 'Plan')
    render({ sessions: [chat] })
    act(() => index.rename(7, '  Launch   plan '))
    act(() => index.togglePin(7))
    expect(index.titleOf(chat)).toBe('Launch plan')
    expect(index.isPinned(7)).toBe(true)
    // An empty name keeps the title it had.
    act(() => index.rename(7, '   '))
    expect(index.titleOf(chat)).toBe('Launch plan')
    expect(readAgentChatIndexForWorkspace('/ws')).toEqual({ 7: { title: 'Launch plan', pinned: true } })

    render({ rootPath: '/other', sessions: [chat] })
    expect(index.titleOf(chat)).toBe('Plan')
    expect(index.isPinned(7)).toBe(false)
  })
})

describe('useAgentChatIndex delete with undo', () => {
  it('hides a deleted chat at once and deletes it in the runtime after five seconds', async () => {
    vi.useFakeTimers()
    const chats = [session(1, 'Keep'), session(2, 'Drop')]
    const options = render({ sessions: chats })
    act(() => index.rename(2, 'Drop me'))

    act(() => index.remove(chats[1]))
    expect(index.sessions.map((each) => each.id)).toEqual([1])
    expect(mocks.info).toHaveBeenCalledWith('Deleted “Drop me”', expect.objectContaining({ duration: AGENT_CHAT_UNDO_MS }))
    expect(options.deleteChat).not.toHaveBeenCalled()

    act(() => vi.advanceTimersByTime(AGENT_CHAT_UNDO_MS - 1))
    expect(options.deleteChat).not.toHaveBeenCalled()
    await act(async () => {
      vi.advanceTimersByTime(1)
      await Promise.resolve()
    })
    expect(options.deleteChat).toHaveBeenCalledWith(2)
    expect(readAgentChatIndexForWorkspace('/ws')).toEqual({})
  })

  it('brings a deleted chat back with Undo, and never deletes it', () => {
    vi.useFakeTimers()
    const chats = [session(1, 'Keep'), session(2, 'Drop')]
    const options = render({ sessions: chats })

    act(() => index.remove(chats[1]))
    expect(index.sessions).toHaveLength(1)
    const undo = mocks.info.mock.calls[0][1].action
    expect(undo.label).toBe('Undo')
    act(() => undo.onClick())

    expect(index.sessions.map((each) => each.id)).toEqual([1, 2])
    expect(mocks.dismiss).toHaveBeenCalledWith('agent-chat-delete-2')
    act(() => vi.advanceTimersByTime(AGENT_CHAT_UNDO_MS * 2))
    expect(options.deleteChat).not.toHaveBeenCalled()
  })

  it('shows the chat again when the runtime could not delete it', async () => {
    vi.useFakeTimers()
    const chats = [session(3, 'Stays')]
    render({ sessions: chats, deleteChat: vi.fn(async () => false) })
    act(() => index.remove(chats[0]))
    expect(index.sessions).toHaveLength(0)
    await act(async () => {
      vi.advanceTimersByTime(AGENT_CHAT_UNDO_MS)
      await Promise.resolve()
    })
    expect(index.sessions).toHaveLength(1)
  })

  it('deletes a chat still waiting for its Undo when the workspace closes', () => {
    vi.useFakeTimers()
    const chats = [session(4, 'Gone')]
    const options = render({ sessions: chats })
    act(() => index.remove(chats[0]))
    act(() => root.unmount())
    expect(options.deleteChat).toHaveBeenCalledWith(4)
    root = createRoot(container)
  })
})

describe('useAgentChatIndex search text', () => {
  it('searches the messages of chats whose log is read, and reads the others once a search asks', async () => {
    mocks.listAgentSessionEvents.mockResolvedValue({
      items: [
        { seq: 0, at: 1, type: 'turn/start', turn: 1 },
        { seq: 1, at: 2, type: 'step/start', turn: 1, step: 1 },
        { seq: 2, at: 3, type: 'user/message', content: [{ type: 'text', text: 'Where is the invoice?' }], source: { kind: 'user' } },
      ],
    })
    render({ sessions: [session(1, 'Loaded'), session(2, 'Not loaded')], views: { 1: viewWith('Plan the trip', 'Booked the train.') } })
    expect(index.contentOf(1)).toBe('Plan the trip\nBooked the train.')
    expect(index.contentOf(2)).toBe('')

    await act(async () => {
      await index.loadContent()
    })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(1)
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledWith(2, -1)
    expect(index.contentOf(2)).toBe('Where is the invoice?')

    // Read once: the log is read again only after the chat changed.
    await act(async () => {
      await index.loadContent()
    })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(1)
  })
})
