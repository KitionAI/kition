import { act, createElement, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  listAgentSessionEvents: vi.fn(),
  deleteAgentSession: vi.fn(),
  info: vi.fn(),
  dismiss: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  deleteAgentSession: mocks.deleteAgentSession,
}))
vi.mock('@/lib/notify', () => ({ notify: { info: mocks.info, dismiss: mocks.dismiss } }))

import type { AgentSession, AgentSessionChange } from '@/api/agent'
import type { AgentSessionView, AgentTurnView } from '@/features/agent/lib/agentSessionView'
import { chatIdentity, keptByWorkspace } from '@/features/agent/lib/__fixtures__/chatIdentity'
import { nameAgentChats } from '@/features/agent/lib/agentChatStorage'
import { keptAgentDrafts } from '@/features/agent/lib/agentComposerStore'
import { mayLeaveDesktop } from '@/services/desktopLeave'
import { AGENT_CHAT_UNDO_MS, useAgentChatIndex, type AgentChatIndex } from './useAgentChatIndex'

type Options = Parameters<typeof useAgentChatIndex>[0]
type Log = { items: unknown[] }

function session(id: number, title = 'New chat', updatedAt = 1): AgentSession {
  return { id, user_id: 1, title, agent: 'kition', created_at: 1, updated_at: updatedAt }
}

function viewWith(userText: string, reply = ''): AgentSessionView {
  const turn = {
    turn: 1, startedAt: 1, source: 'user', userText, userImages: [], steps: [], toolRuns: [], deliverables: [], retries: [], reply,
  } satisfies AgentTurnView
  return { cursor: 3, turns: [turn], live: null, running: false }
}

/** One page of a chat's log with one message of the person's. */
function logWith(text: string): Log {
  return {
    items: [
      { seq: 0, at: 1, type: 'turn/start', turn: 1 },
      { seq: 1, at: 2, type: 'step/start', turn: 1, step: 1 },
      { seq: 2, at: 3, type: 'user/message', content: [{ type: 'text', text }], source: { kind: 'user' } },
    ],
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((done, fail) => {
    resolve = done
    reject = fail
  })
  return { promise, resolve, reject }
}

/** The reads of chats' logs, each answered by the test. */
function readsByHand() {
  const reads = new Map<number, ReturnType<typeof deferred<Log>>>()
  mocks.listAgentSessionEvents.mockImplementation((id: number) => {
    const read = deferred<Log>()
    reads.set(id, read)
    return read.promise
  })
  return reads
}

async function settle() {
  for (let tick = 0; tick < 5; tick += 1) await Promise.resolve()
}

let container: HTMLDivElement
let root: Root
let index: AgentChatIndex
let current: Options
const updateChat = vi.fn<Options['updateChat']>()

/** The hook beside a list that keeps what `updateChat` changes, as `useAgentChats` does. */
function Probe(props: Options) {
  const [changes, setChanges] = useState<Record<string, AgentSessionChange>>({})
  const key = (id: number) => `${props.rootPath}#${id}`
  index = useAgentChatIndex({
    ...props,
    sessions: props.sessions.map((each) => ({ ...each, ...changes[key(each.id)] })),
    updateChat: (chat, change) => {
      setChanges((current) => ({ ...current, [key(chat.id)]: { ...current[key(chat.id)], ...change } }))
      return props.updateChat(chat, change)
    },
  })
  return null
}

/** What the runtime was asked to keep, in order. */
const kept = () => updateChat.mock.calls.map(([chat, change]) => [chat.id, change])

function render(props: Partial<Options> = {}) {
  current = {
    rootPath: '/ws',
    sessions: [],
    views: {},
    histories: {},
    pendingUserText: {},
    updateChat,
    deleteChat: vi.fn(async () => true),
    suspendChat: vi.fn(),
    ...props,
  }
  act(() => root.render(createElement(Probe, current)))
  return current
}

beforeEach(() => {
  window.localStorage.clear()
  for (const mock of Object.values(mocks)) mock.mockReset()
  updateChat.mockReset()
  updateChat.mockResolvedValue(undefined)
  mocks.deleteAgentSession.mockResolvedValue({ deleted: true })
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
  it('shows a title from the first message as soon as it is sent, and keeps it once the turn is logged', () => {
    const chat = session(5)
    render({ sessions: [chat] })
    expect(index.titleOf(chat)).toBe('')

    render({ sessions: [chat], pendingUserText: { 5: 'Summarize @{Docs/Q3 plan.kdoc} for the board' } })
    expect(index.titleOf(chat)).toBe('Summarize Q3 plan.kdoc for the board')
    // Shown only: the send has not been taken yet.
    expect(kept()).toEqual([])

    render({ sessions: [chat], views: { 5: viewWith('Summarize @{Docs/Q3 plan.kdoc} for the board') } })
    expect(kept()).toEqual([[5, { title: 'Summarize Q3 plan.kdoc for the board' }]])

    // Later messages and the runtime's own title after the reply do not replace it, and it is told once.
    render({ sessions: [session(5, 'Board summary')], views: { 5: viewWith('Summarize @{Docs/Q3 plan.kdoc} for the board') }, pendingUserText: { 5: 'And shorter' } })
    expect(index.titleOf(index.sessions[0])).toBe('Summarize Q3 plan.kdoc for the board')
    expect(kept()).toHaveLength(1)
  })

  it('titles a chat of an agent on this computer from the message, not the context Kition logged before it', () => {
    const chat = session(4)
    render({ sessions: [chat], pendingUserText: { 4: 'Summarize this' } })
    expect(index.titleOf(chat)).toBe('Summarize this')
    render({ sessions: [chat], views: { 4: viewWith('<kition-context>\nOpen document: Docs/Plan.md\n</kition-context>\n\nSummarize this') } })
    expect(index.titleOf(index.sessions[0])).toBe('Summarize this')
    expect(kept()).toEqual([[4, { title: 'Summarize this' }]])
  })

  it('keeps the title shown before the runtime named the chat', () => {
    const chat = session(9)
    render({ sessions: [chat], pendingUserText: { 9: 'Draft the launch email' } })
    render({ sessions: [session(9, 'Launch email')], views: { 9: viewWith('Draft the launch email') } })
    expect(index.titleOf(index.sessions[0])).toBe('Draft the launch email')
    expect(kept()).toEqual([[9, { title: 'Draft the launch email' }]])
  })

  it('leaves a chat untitled when its send never started (a cancelled sign-in)', () => {
    const chat = session(8)
    render({ sessions: [chat], pendingUserText: { 8: 'Plan the offsite' } })
    expect(index.titleOf(chat)).toBe('Plan the offsite')
    render({ sessions: [chat], pendingUserText: {} })
    expect(index.titleOf(chat)).toBe('')
    expect(kept()).toEqual([])
  })

  it('leaves a chat the runtime named before alone', () => {
    const chat = session(6, 'Older chat')
    render({ sessions: [chat], views: { 6: viewWith('Something else entirely') } })
    expect(index.titleOf(chat)).toBe('Older chat')
    expect(kept()).toEqual([])
  })

  it('renames and pins a chat through the runtime, and keeps nothing of it on this computer', () => {
    const chat = session(7, 'Plan')
    render({ sessions: [chat] })
    act(() => index.rename(7, '  Launch   plan '))
    act(() => index.togglePin(7))
    expect(index.titleOf(index.sessions[0])).toBe('Launch plan')
    expect(index.isPinned(7)).toBe(true)
    // An empty name keeps the title it had, and a chat that is not listed is not changed.
    act(() => index.rename(7, '   '))
    act(() => index.rename(70, 'Nobody'))
    expect(index.titleOf(index.sessions[0])).toBe('Launch plan')
    act(() => index.togglePin(7))
    expect(index.isPinned(7)).toBe(false)
    expect(kept()).toEqual([[7, { own_title: 'Launch plan' }], [7, { pinned: true }], [7, { pinned: false }]])
    expect(window.localStorage.length).toBe(0)

    // The chat with that number in another workspace is another chat.
    render({ rootPath: '/other', sessions: [chat] })
    expect(index.titleOf(index.sessions[0])).toBe('Plan')
    expect(index.isPinned(7)).toBe(false)
  })

  it('does not tell the runtime over and over that a chat is called what an untitled one is', () => {
    const views = { 6: viewWith('New chat') }
    render({ sessions: [session(6)], pendingUserText: { 6: 'New chat' } })
    for (let update = 0; update < 3; update += 1) render({ sessions: [session(6)], views })
    expect(kept()).toEqual([])
  })

  it('shows the names and pins the chats came with, and leaves a chat the person named alone', () => {
    const named = { ...session(3), own_title: 'Our trip', pinned: true }
    render({ sessions: [named, session(4, 'Plan')], views: { 3: viewWith('Where do we go?') } })
    expect(index.titleOf(named)).toBe('Our trip')
    expect([3, 4].map((id) => index.isPinned(id))).toEqual([true, false])
    expect(kept()).toEqual([])
  })
})

describe('useAgentChatIndex delete with undo', () => {
  it('hides a deleted chat at once, holds its queue, and deletes it in the runtime after five seconds', async () => {
    vi.useFakeTimers()
    const chats = [session(1, 'Keep'), session(2, 'Drop')]
    const options = render({ sessions: chats })
    act(() => index.rename(2, 'Drop me'))

    act(() => index.remove(index.sessions[1]))
    expect(index.sessions.map((each) => each.id)).toEqual([1])
    expect(index.deletingCount).toBe(1)
    expect(options.suspendChat).toHaveBeenCalledWith(2, true)
    // Five seconds, as the issue asks, whatever the constant says.
    expect(AGENT_CHAT_UNDO_MS).toBe(5000)
    expect(mocks.info).toHaveBeenCalledWith('Deleted “Drop me”', expect.objectContaining({ duration: 5000 }))
    expect(options.deleteChat).not.toHaveBeenCalled()

    act(() => vi.advanceTimersByTime(4999))
    expect(options.deleteChat).not.toHaveBeenCalled()
    await act(async () => {
      vi.advanceTimersByTime(1)
      await settle()
    })
    expect(options.deleteChat).toHaveBeenCalledWith(2)
    expect(index.deletingCount).toBe(0)
  })

  it('brings a deleted chat back with Undo, lets its queue go again, and never deletes it', () => {
    vi.useFakeTimers()
    const chats = [session(1, 'Keep'), session(2, 'Drop')]
    const options = render({ sessions: chats })

    act(() => index.remove(chats[1]))
    expect(index.sessions).toHaveLength(1)
    const undo = mocks.info.mock.calls[0][1].action
    expect(undo.label).toBe('Undo')
    act(() => undo.onClick())

    expect(index.sessions.map((each) => each.id)).toEqual([1, 2])
    expect(index.deletingCount).toBe(0)
    expect(options.suspendChat).toHaveBeenLastCalledWith(2, false)
    expect(mocks.dismiss).toHaveBeenCalledWith('agent-chat-delete-2')
    act(() => vi.advanceTimersByTime(AGENT_CHAT_UNDO_MS * 2))
    expect(options.deleteChat).not.toHaveBeenCalled()
  })

  it('shows the chat again, with its queue, when the runtime could not delete it', async () => {
    vi.useFakeTimers()
    const chats = [session(3, 'Stays')]
    const options = render({ sessions: chats, deleteChat: vi.fn(async () => false) })
    act(() => index.remove(chats[0]))
    expect(index.sessions).toHaveLength(0)
    await act(async () => {
      vi.advanceTimersByTime(AGENT_CHAT_UNDO_MS)
      await settle()
    })
    expect(index.sessions).toHaveLength(1)
    expect(options.suspendChat).toHaveBeenLastCalledWith(3, false)
  })

  it('deletes a chat still waiting for its Undo in its own workspace when another workspace opens', async () => {
    vi.useFakeTimers()
    nameAgentChats('/a', [{ id: 4, ...chatIdentity(4, 'a'), earlier: true }])
    nameAgentChats('/b', [{ id: 40, ...chatIdentity(40, 'b') }])
    keptAgentDrafts.write(4, 'half a message')
    // An earlier version kept the chat's name in this window.
    window.localStorage.setItem('kition.agent.chat-index.v1', JSON.stringify({ '/a': { 4: { title: 'Gone' } } }))
    keptAgentDrafts.write(40, 'a draft of B')
    const inA = render({ rootPath: '/a', sessions: [session(4, 'Gone')] })
    act(() => index.remove(inA.sessions[0]))

    const inB = render({ rootPath: '/b', sessions: [session(40, 'B chat')] })
    await act(async () => {
      await settle()
    })
    // In A, not through the delete of the workspace shown now (B's).
    expect(inA.deleteChat).not.toHaveBeenCalled()
    expect(inB.deleteChat).not.toHaveBeenCalled()
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(4)
    expect(mocks.dismiss).toHaveBeenCalledWith('agent-chat-delete-4')
    expect(keptByWorkspace('kition.agent.drafts.v2').a).toBeUndefined()
    expect(window.localStorage.getItem('kition.agent.chat-index.v1')).toBeNull()
    expect(keptByWorkspace('kition.agent.drafts.v2').b).toEqual({ 40: 'a draft of B' })
    expect(index.sessions.map((each) => each.id)).toEqual([40])

    act(() => vi.advanceTimersByTime(AGENT_CHAT_UNDO_MS * 2))
    expect(mocks.deleteAgentSession).toHaveBeenCalledTimes(1)
  })

  it('deletes a chat still waiting for its Undo when the workspace closes', () => {
    vi.useFakeTimers()
    const chats = [session(4, 'Gone')]
    const options = render({ sessions: chats })
    act(() => index.remove(chats[0]))
    act(() => root.unmount())
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(4)
    expect(options.deleteChat).not.toHaveBeenCalled()
    root = createRoot(container)
  })

  it('runs and waits for the deletes still waiting for their Undo before the window leaves', async () => {
    const chats = [session(1, 'Keep'), session(2, 'Drop')]
    render({ sessions: chats })
    nameAgentChats('/ws', [{ id: 2, ...chatIdentity(2) }])
    keptAgentDrafts.write(2, 'unsent')
    const runtime = deferred<{ deleted: boolean }>()
    mocks.deleteAgentSession.mockReturnValue(runtime.promise)
    act(() => index.remove(chats[1]))

    let left = false
    const leaving = mayLeaveDesktop('quit').then((may) => {
      left = may
    })
    await settle()
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(2)
    expect(left).toBe(false)

    runtime.resolve({ deleted: true })
    await leaving
    expect(left).toBe(true)
    expect(keptByWorkspace('kition.agent.drafts.v2'), 'nothing is kept of any chat').toEqual({})
  })
})

describe('useAgentChatIndex search text', () => {
  it('searches the messages of chats whose log is read, and reads the others once a search asks', async () => {
    mocks.listAgentSessionEvents.mockResolvedValue(logWith('Where is the invoice?'))
    render({ sessions: [session(1, 'Loaded'), session(2, 'Not loaded')], views: { 1: viewWith('Plan the trip', 'Booked the train.') } })
    expect(index.contentOf(1)).toBe('Plan the trip\nBooked the train.')
    expect(index.contentOf(2)).toBe('')

    await act(async () => {
      index.loadContent(new Set())
      await settle()
    })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(1)
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledWith(2, -1)
    expect(index.contentOf(2)).toBe('Where is the invoice?')

    // Read once: the log is read again only after the chat changed.
    await act(async () => {
      index.loadContent(new Set())
      await settle()
    })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(1)
    render({ ...current, sessions: [session(1, 'Loaded'), session(2, 'Not loaded', 2)] })
    await act(async () => {
      index.loadContent(new Set())
      await settle()
    })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(2)
  })

  it('reads four logs at a time, stops when asked, and does not read a failed one again for the same search', async () => {
    const reads = readsByHand()
    render({ sessions: [1, 2, 3, 4, 5, 6].map((id) => session(id, `Chat ${id}`)) })
    const failed = new Set<number>()
    let stop: () => void = () => undefined
    await act(async () => {
      stop = index.loadContent(failed)
      await settle()
    })
    expect([...reads.keys()]).toEqual([1, 2, 3, 4])

    await act(async () => {
      reads.get(1)!.reject(new Error('offline'))
      await settle()
    })
    expect([...reads.keys()]).toEqual([1, 2, 3, 4, 5])
    expect(failed).toEqual(new Set([1]))

    stop()
    await act(async () => {
      reads.get(2)!.resolve(logWith('Second chat'))
      await settle()
    })
    // Stopped: nothing more starts, and what was being read is kept.
    expect([...reads.keys()]).toEqual([1, 2, 3, 4, 5])
    expect(index.contentOf(2)).toBe('Second chat')

    const before = new Set(reads.keys())
    await act(async () => {
      index.loadContent(failed)
      await settle()
    })
    const started = [...reads.keys()].filter((id) => !before.has(id))
    // Not the failed one, not the one read, not those still being read: only the one never started.
    expect(started).toEqual([6])
  })

  it('keeps the logs a stopped search was reading for the search started again, which finds them', async () => {
    const reads = readsByHand()
    render({ sessions: [session(1, 'Chat 1'), session(2, 'Chat 2')] })
    let stop: () => void = () => undefined
    await act(async () => {
      stop = index.loadContent(new Set())
      await settle()
    })
    expect([...reads.keys()]).toEqual([1, 2])

    // The history closed and opened again while both were read.
    stop()
    await act(async () => {
      index.loadContent(new Set())
      await settle()
    })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(2)

    await act(async () => {
      reads.get(1)!.resolve(logWith('The invoice of March'))
      reads.get(2)!.resolve(logWith('The trip to Lyon'))
      await settle()
    })
    expect(index.contentOf(1)).toBe('The invoice of March')
    expect(index.contentOf(2)).toBe('The trip to Lyon')
  })

  it('searches the conversation a branched chat carries, and a message without the context Kition put before it', () => {
    const branched = viewWith('<kition-context>\nOpen document: Plan.md\n</kition-context>\n\nSummarize this', 'Done.')
    render({
      sessions: [session(1), session(2, 'Not loaded')],
      views: { 1: branched },
      histories: {
        1: { replaced: [], branch: { title: 'Plan', transcript: [{ role: 'user', text: 'Plan the launch' }] } },
        2: { replaced: [], branch: { title: 'Trip', transcript: [{ role: 'assistant', text: 'Booked the train.' }] } },
      },
    })
    expect(index.contentOf(1)).toBe('Plan the launch\nSummarize this\nDone.')
    expect(index.contentOf(2)).toBe('Booked the train.')
  })

  it('reads the chats of the workspace shown, whatever another workspace was still reading', async () => {
    const reads = readsByHand()
    render({ rootPath: '/a', sessions: [session(1, 'A chat')] })
    await act(async () => {
      index.loadContent(new Set())
      await settle()
    })
    render({ rootPath: '/b', sessions: [session(2, 'B chat')] })
    await act(async () => {
      index.loadContent(new Set())
      await settle()
    })
    expect([...reads.keys()]).toEqual([1, 2])

    await act(async () => {
      reads.get(1)!.resolve(logWith('From A'))
      reads.get(2)!.resolve(logWith('From B'))
      await settle()
    })
    expect(index.contentOf(1)).toBe('')
    expect(index.contentOf(2)).toBe('From B')
  })
})
