import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  cancelAgentTurn: vi.fn(),
  createAgentSession: vi.fn(),
  deleteAgentSession: vi.fn(),
  listAgents: vi.fn(),
  listAgentSessionEvents: vi.fn(),
  listAgentSessions: vi.fn(),
  streamAgentMessage: vi.fn(),
  updateAgentSession: vi.fn(),
  info: vi.fn(),
  dismiss: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: mocks.cancelAgentTurn,
  listAgents: mocks.listAgents,
  createAgentSession: mocks.createAgentSession,
  deleteAgentSession: mocks.deleteAgentSession,
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgentSessions: mocks.listAgentSessions,
  streamAgentMessage: mocks.streamAgentMessage,
  updateAgentSession: mocks.updateAgentSession,
}))

vi.mock('@/lib/notify', () => ({ notify: { info: mocks.info, dismiss: mocks.dismiss, error: vi.fn(), success: vi.fn() } }))

vi.mock('@/services/desktop', () => ({
  isDesktopRuntime: () => true,
  listWorkspaceDocuments: () => Promise.resolve({ items: [] }),
}))

vi.mock('@/services/desktopNotifications', () => ({
  notifyFromAgentEvent: vi.fn(),
}))

vi.mock('@/i18n', () => ({
  getCurrentLocale: () => 'en-US',
  getLanguageNameForLocale: () => 'English',
}))

import type { AgentSession } from '@/api/agent'
import { chatIdentity, keptByWorkspace } from '@/features/agent/lib/__fixtures__/chatIdentity'
import { nameAgentChats } from '@/features/agent/lib/agentChatStorage'
import { keptAgentDrafts } from '@/features/agent/lib/agentComposerStore'
import { useWorkspaceAgent } from './useWorkspaceAgent'
import { useAgentChatIndex } from './useAgentChatIndex'

const settings = {
  providers: {
    openai: {
      enabled: true,
      label: 'OpenAI',
      baseUrl: 'https://api.openai.com/v1',
      apiKey: 'sk-test',
      discoveredModels: ['gpt-4.1'],
    },
  },
  models: {
    activeProvider: 'openai',
    selectedModelByProvider: { openai: 'gpt-4.1' },
    preferredChatModel: '',
    preferredWritingModel: '',
  },
} as any

/** Kition Agent on a Kition account: each send waits for the account first. */
const hostedSettings = {
  providers: {
    kition_console: { enabled: true, label: 'Kition Cloud', baseUrl: '', apiKey: '', discoveredModels: ['gpt-5.5'] },
  },
  models: {
    activeProvider: 'kition_console',
    selectedModelByProvider: { kition_console: 'gpt-5.5' },
    preferredChatModel: '',
    preferredWritingModel: '',
  },
} as any

/** A chat of the workspace `workspace`, which an earlier version made. */
function chat(id: number, title: string, workspace = 'a'): AgentSession {
  return { id, ...chatIdentity(id, workspace), earlier: true, user_id: 1, title, agent: 'kition', created_at: 1, updated_at: 1 }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => {
    resolve = done
  })
  return { promise, resolve }
}

async function flushAsyncWork() {
  for (let tick = 0; tick < 4; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

/** A stream that stays open until `finish`. */
function openTurns() {
  const turns: { content: string; finish: () => void }[] = []
  mocks.streamAgentMessage.mockImplementation((args: any) => new Promise<void>((resolve, reject) => {
    args.signal?.addEventListener('abort', () => reject(Object.assign(new Error('aborted'), { name: 'AbortError' })))
    turns.push({ content: args.content, finish: () => resolve() })
  }))
  return turns
}

type Mounted = { agent: ReturnType<typeof useWorkspaceAgent>; chats: ReturnType<typeof useAgentChatIndex> }

let container: HTMLDivElement
let root: Root
const latest: { current: Mounted | null } = { current: null }

const namesKey = 'kition.agent.chat-index.v1'
const keepNames = (names: object) => window.localStorage.setItem(namesKey, JSON.stringify(names))
const keptNames = () => JSON.parse(window.localStorage.getItem(namesKey) ?? 'null')

type HarnessOptions = { settings?: unknown; onError?: (message: string) => void; ensureHostedAccountReady?: () => Promise<boolean> }

/** The agent and its chats' history of one workspace, as the workspace screen puts them together. */
function Harness({ rootPath, options }: { rootPath: string; options: HarnessOptions }) {
  const agent = useWorkspaceAgent({ settings, rootPath, onError: vi.fn(), onFeedback: vi.fn(), ...options } as any)
  const chats = useAgentChatIndex({
    rootPath,
    sessions: agent.agentSessions,
    views: agent.agentSessionViews,
    histories: agent.agentChatHistories,
    pendingUserText: agent.agentPendingUserText,
    updateChat: agent.updateAgentChat,
    deleteChat: agent.deleteAgentChat,
    suspendChat: agent.suspendAgentChat,
  })
  latest.current = { agent, chats }
  return null
}

async function show(rootPath: string, options: HarnessOptions = {}) {
  await act(async () => {
    root.render(createElement(Harness, { rootPath, options }))
    await flushAsyncWork()
  })
  return latest as { current: Mounted }
}

beforeEach(() => {
  for (const mock of Object.values(mocks)) mock.mockReset()
  mocks.listAgents.mockResolvedValue({ items: [] })
  mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
  mocks.cancelAgentTurn.mockResolvedValue({ cancelled: true })
  mocks.deleteAgentSession.mockResolvedValue({ deleted: true })
  mocks.updateAgentSession.mockResolvedValue({})
  window.localStorage.clear()
  nameAgentChats('/a', [chat(1, 'A chat'), chat(7, 'Outline')])
  nameAgentChats('/b', [chat(2, 'B chat', 'b')])
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
})

describe('AI Chat history across workspaces', () => {
  it('deletes a chat of workspace A in A when B opens within its Undo, and B lists its chats with its drafts', async () => {
    const listOfB = deferred<{ items: AgentSession[] }>()
    mocks.listAgentSessions.mockImplementation(() => (mocks.listAgentSessions.mock.calls.length === 1
      ? Promise.resolve({ items: [chat(1, 'A chat')] })
      : listOfB.promise))
    keptAgentDrafts.write(1, 'draft of A')
    // Names an earlier version kept in this window, which the runtime could not take yet.
    mocks.updateAgentSession.mockRejectedValue(new Error('disk full'))
    keepNames({ '/a': { 1: { title: 'Renamed in A' } }, '/b': { 2: { title: 'Renamed in B' } } })
    keptAgentDrafts.write(2, 'draft of B')
    const a = await show('/a')
    expect(a.current.agent.agentSessions.map((each) => each.id)).toEqual([1])
    expect(Object.keys(keptNames())).toEqual(['/a', '/b'])

    act(() => a.current.chats.remove(a.current.agent.agentSessions[0]))
    const b = await show('/b')
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(1)
    // The runtime answered A's delete first; B's list, answered after it, still shows.
    await act(async () => {
      listOfB.resolve({ items: [chat(2, 'B chat', 'b')] })
      await flushAsyncWork()
    })
    expect(b.current.agent.agentSessions.map((each) => each.id)).toEqual([2])
    expect(b.current.chats.sessions.map((each) => each.id)).toEqual([2])
    expect(b.current.agent.agentDrafts).toEqual({ 2: 'draft of B' })
    expect(keptByWorkspace('kition.agent.drafts.v2').b).toEqual({ 2: 'draft of B' })
    expect(keptByWorkspace('kition.agent.drafts.v2').a).toBeUndefined()
    expect(keptNames()).toEqual({ '/b': { 2: { title: 'Renamed in B' } } })
  })

  it('leaves workspace B as it is when a delete of A is answered after B opened', async () => {
    const deleted = deferred<{ deleted: boolean }>()
    mocks.deleteAgentSession.mockReturnValue(deleted.promise)
    const listOfB = deferred<{ items: AgentSession[] }>()
    mocks.listAgentSessions.mockImplementation(() => (mocks.listAgentSessions.mock.calls.length === 1
      ? Promise.resolve({ items: [chat(1, 'A chat')] })
      : listOfB.promise))
    keptAgentDrafts.write(1, 'draft of A')
    keptAgentDrafts.write(2, 'draft of B')
    const a = await show('/a')
    let answer: Promise<boolean> | null = null
    act(() => {
      answer = a.current.agent.deleteAgentChat(1)
    })

    const b = await show('/b')
    await act(async () => {
      deleted.resolve({ deleted: true })
      await answer
      listOfB.resolve({ items: [chat(2, 'B chat', 'b')] })
      await flushAsyncWork()
    })
    await expect(answer).resolves.toBe(true)
    expect(b.current.agent.agentSessions.map((each) => each.id)).toEqual([2])
    expect(b.current.agent.agentDrafts).toEqual({ 2: 'draft of B' })
    expect(keptByWorkspace('kition.agent.drafts.v2').a).toBeUndefined()
  })

  it('sends nothing a chat queued while its delete waits for Undo, and sends it once Undo brings the chat back', async () => {
    const turns = openTurns()
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(7, 'Outline')] })
    const ws = await show('/ws')
    await act(async () => ws.current.agent.setAgentDraft(7, 'Write the outline'))
    await act(async () => {
      ws.current.agent.sendAiComposerMessage(7)
      await flushAsyncWork()
    })
    await act(async () => ws.current.agent.setAgentDraft(7, 'Then add a summary'))
    await act(async () => ws.current.agent.queueAgentDraft(7))

    act(() => ws.current.chats.remove(ws.current.agent.agentSessions[0]))
    await act(async () => {
      turns[0].finish()
      await flushAsyncWork()
    })
    expect(turns.map((turn) => turn.content)).toEqual(['Write the outline'])
    expect(ws.current.agent.agentQueues[7]).toHaveLength(1)

    const undo = mocks.info.mock.calls[0][1].action
    await act(async () => {
      undo.onClick()
      await flushAsyncWork()
    })
    expect(turns.map((turn) => turn.content)).toEqual(['Write the outline', 'Then add a summary'])
    await act(async () => {
      turns[1].finish()
      await flushAsyncWork()
    })
  })

  it('ends a send waiting for the account when its chat is deleted: no draft comes back, nothing is held', async () => {
    let ready: (value: boolean) => void = () => undefined
    const ensureHostedAccountReady = vi.fn(() => new Promise<boolean>((resolve) => {
      ready = resolve
    }))
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(7, 'Outline')] })
    const ws = await show('/ws', { settings: hostedSettings, ensureHostedAccountReady })
    await act(async () => ws.current.agent.setAgentDraft(7, 'Write the outline'))
    await act(async () => {
      ws.current.agent.sendAiComposerMessage(7)
      await flushAsyncWork()
    })
    expect(ensureHostedAccountReady).toHaveBeenCalledOnce()

    await act(async () => {
      await ws.current.agent.deleteAgentChat(7)
    })
    // The sign-in is cancelled after the delete.
    await act(async () => {
      ready(false)
      await flushAsyncWork()
    })
    expect(keptAgentDrafts.read(7)).toBeUndefined()
    expect(ws.current.agent.agentDrafts[7]).toBeUndefined()
    expect(ws.current.agent.agentQueueHeld.has(7)).toBe(false)
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
  })

  it('lets the queue of a chat whose delete the runtime refused go on: stopping its turn for the delete held nothing', async () => {
    const turns = openTurns()
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(7, 'Outline')] })
    mocks.deleteAgentSession.mockRejectedValue(new Error('The runtime is busy'))
    const ws = await show('/ws')
    await act(async () => ws.current.agent.setAgentDraft(7, 'Write the outline'))
    await act(async () => {
      ws.current.agent.sendAiComposerMessage(7)
      await flushAsyncWork()
    })
    await act(async () => ws.current.agent.setAgentDraft(7, 'Then add a summary'))
    await act(async () => ws.current.agent.queueAgentDraft(7))

    let deleted: boolean | null = null
    await act(async () => {
      deleted = await ws.current.agent.deleteAgentChat(7)
      await flushAsyncWork()
    })
    expect(deleted).toBe(false)
    expect(ws.current.agent.agentQueueHeld.has(7)).toBe(false)
    expect(turns.map((turn) => turn.content)).toEqual(['Write the outline', 'Then add a summary'])
    await act(async () => {
      turns[1].finish()
      await flushAsyncWork()
    })
  })

  it('deletes a chat when this computer cannot store that it forgot it', async () => {
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(7, 'Outline'), chat(8, 'Notes')] })
    const ws = await show('/ws')
    const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('The quota has been exceeded.', 'QuotaExceededError')
    })
    try {
      let deleted: boolean | null = null
      await act(async () => {
        deleted = await ws.current.agent.deleteAgentChat(7)
      })
      expect(deleted).toBe(true)
      expect(ws.current.agent.agentSessions.map((each) => each.id)).toEqual([8])
    } finally {
      full.mockRestore()
    }
  })

  it('branches a renamed chat under the title the history shows', async () => {
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(7, 'Runtime title')] })
    mocks.listAgentSessionEvents.mockResolvedValue({
      items: [
        { seq: 0, at: 1, type: 'turn/start', turn: 1 },
        { seq: 1, at: 2, type: 'step/start', turn: 1, step: 1 },
        { seq: 2, at: 3, type: 'user/message', content: [{ type: 'text', text: 'Plan the budget' }], source: { kind: 'user' } },
      ],
    })
    mocks.createAgentSession.mockResolvedValue(chat(9, 'New chat'))
    const ws = await show('/ws')
    act(() => ws.current.chats.rename(7, 'Budget review'))
    await act(async () => {
      await ws.current.agent.openAgentSession(ws.current.agent.agentSessions[0])
      await flushAsyncWork()
    })
    await act(async () => {
      await ws.current.agent.branchAgentChat(7, 1)
      await flushAsyncWork()
    })
    expect(ws.current.agent.agentChatHistories[9]?.branch?.title).toBe('Budget review')
  })
})

describe('AI Chat names and pins', () => {
  it('shows a new name and a pin at once and keeps them in the runtime', async () => {
    mocks.listAgentSessions.mockResolvedValue({ items: [{ ...chat(1, 'Plan'), own_title: 'Our plan', pinned: true }, chat(2, 'Trip')] })
    const { current } = await show('/a')
    const seen = () => latest.current!.chats
    expect(seen().sessions.map((each) => [seen().titleOf(each), seen().isPinned(each.id)])).toEqual([['Our plan', true], ['Trip', false]])

    act(() => {
      current.chats.rename(2, 'Lyon')
    })
    await act(async () => {
      seen().togglePin(2)
      await flushAsyncWork()
    })
    expect(seen().sessions.map((each) => [seen().titleOf(each), seen().isPinned(each.id)])).toEqual([['Our plan', true], ['Lyon', true]])
    expect(mocks.updateAgentSession.mock.calls).toEqual([[2, { own_title: 'Lyon' }], [2, { pinned: true }]])
    expect(Object.keys(window.localStorage).filter((key) => key.includes('chat-index'))).toEqual([])
  })

  it('takes a name back, and says so, when the runtime could not keep it', async () => {
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(2, 'Trip')] })
    mocks.updateAgentSession.mockRejectedValue(new Error('disk full'))
    const onError = vi.fn()
    const { current } = await show('/a', { onError })
    await act(async () => {
      current.chats.rename(2, 'Lyon')
      await flushAsyncWork()
    })
    expect(latest.current!.chats.titleOf(latest.current!.chats.sessions[0])).toBe('Trip')
    expect(onError).toHaveBeenCalledWith('disk full')
  })

  it('sends a chat\'s changes one after another, and shows what the runtime has when one was not kept', async () => {
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(2, 'Trip'), chat(3, 'Plan')] })
    const answers: ((kept: boolean) => void)[] = []
    mocks.updateAgentSession.mockImplementation(() => new Promise((resolve, reject) => {
      answers.push((kept) => (kept ? resolve({}) : reject(new Error('disk full'))))
    }))
    const onError = vi.fn()
    await show('/a', { onError })
    const name = () => latest.current!.chats.titleOf(latest.current!.chats.sessions[0])
    const rename = (sessionId: number, title: string) => act(async () => {
      latest.current!.chats.rename(sessionId, title)
      await flushAsyncWork()
    })
    const answer = (kept: boolean) => act(async () => {
      answers.shift()?.(kept)
      await flushAsyncWork()
    })
    const sent = () => mocks.updateAgentSession.mock.calls.map(([id, change]) => [id, change.own_title])

    await rename(2, 'Lyon')
    await rename(2, 'Paris')
    expect(sent()).toEqual([[2, 'Lyon']])
    // Another chat does not wait for this one.
    await rename(3, 'Budget')
    expect(sent()).toEqual([[2, 'Lyon'], [3, 'Budget']])
    // The older name fails late, and takes nothing of the newer one back.
    await answer(false)
    expect(sent()).toEqual([[2, 'Lyon'], [3, 'Budget'], [2, 'Paris']])
    expect(name()).toBe('Paris')
    await answer(true)
    await answer(true)
    expect(name()).toBe('Paris')
    expect(onError.mock.calls.filter(([message]) => message)).toEqual([['disk full']])

    // The last one fails: the one before it is what the runtime has.
    await rename(2, 'Rome')
    await rename(2, 'Oslo')
    await answer(true)
    await answer(false)
    expect(name()).toBe('Rome')
  })

  it('gives the names and pins an earlier version kept in this window to the runtime once, each workspace\'s its own', async () => {
    keepNames({ '/a': { 2: { title: 'Lyon', pinned: true } }, '/b': { 2: { title: 'Oslo' } } })
    // The runtime, with a chat of the same number in each workspace.
    const kept: Record<string, AgentSession> = { '/a': chat(2, 'Trip'), '/b': chat(2, 'Trip') }
    let served = '/a'
    mocks.listAgentSessions.mockImplementation(async () => ({ items: [kept[served]] }))
    mocks.updateAgentSession.mockImplementation(async (_id: number, change: object) => {
      kept[served] = { ...kept[served], ...change }
      return kept[served]
    })
    const seen = () => {
      const { chats } = latest.current!
      return chats.sessions.map((each) => [chats.titleOf(each), chats.isPinned(each.id)])
    }
    await show('/a')
    expect(seen()).toEqual([['Lyon', true]])
    expect(keptNames()).toEqual({ '/b': { 2: { title: 'Oslo' } } })
    served = '/b'
    await show('/b')
    expect(seen()).toEqual([['Oslo', false]])
    expect(keptNames()).toBeNull()

    served = '/a'
    mocks.updateAgentSession.mockClear()
    await show('/a')
    expect(seen()).toEqual([['Lyon', true]])
    expect(mocks.updateAgentSession).not.toHaveBeenCalled()
  })
})
