import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  cancelAgentTurn: vi.fn(),
  deleteAgentSession: vi.fn(),
  listAgents: vi.fn(),
  listAgentSessionEvents: vi.fn(),
  listAgentSessions: vi.fn(),
  streamAgentMessage: vi.fn(),
  info: vi.fn(),
  dismiss: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: mocks.cancelAgentTurn,
  listAgents: mocks.listAgents,
  createAgentSession: vi.fn(),
  deleteAgentSession: mocks.deleteAgentSession,
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgentSessions: mocks.listAgentSessions,
  streamAgentMessage: mocks.streamAgentMessage,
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
import { writeAgentChatIndexEntry, readAgentChatIndexForWorkspace } from '@/features/agent/lib/agentChatIndex'
import { readAgentDraftsForWorkspace, writeAgentDraftForSession } from '@/features/agent/lib/agentComposerStore'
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

function chat(id: number, title: string): AgentSession {
  return { id, user_id: 1, title, agent: 'kition', created_at: 1, updated_at: 1 }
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

/** The agent and its chats' history of one workspace, as the workspace screen puts them together. */
function Harness({ rootPath }: { rootPath: string }) {
  const agent = useWorkspaceAgent({ settings, rootPath, onError: vi.fn(), onFeedback: vi.fn() } as any)
  const chats = useAgentChatIndex({
    rootPath,
    sessions: agent.agentSessions,
    views: agent.agentSessionViews,
    pendingUserText: agent.agentPendingUserText,
    deleteChat: agent.deleteAgentChat,
    suspendChat: agent.suspendAgentChat,
  })
  latest.current = { agent, chats }
  return null
}

async function show(rootPath: string) {
  await act(async () => {
    root.render(createElement(Harness, { rootPath }))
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
  window.localStorage.clear()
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
    writeAgentDraftForSession('/a', 1, 'draft of A')
    writeAgentChatIndexEntry('/a', 1, { title: 'Renamed in A' })
    writeAgentDraftForSession('/b', 2, 'draft of B')
    const a = await show('/a')
    expect(a.current.agent.agentSessions.map((each) => each.id)).toEqual([1])

    act(() => a.current.chats.remove(a.current.agent.agentSessions[0]))
    const b = await show('/b')
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(1)
    // The runtime answered A's delete first; B's list, answered after it, still shows.
    await act(async () => {
      listOfB.resolve({ items: [chat(2, 'B chat')] })
      await flushAsyncWork()
    })
    expect(b.current.agent.agentSessions.map((each) => each.id)).toEqual([2])
    expect(b.current.chats.sessions.map((each) => each.id)).toEqual([2])
    expect(b.current.agent.agentDrafts).toEqual({ 2: 'draft of B' })
    expect(readAgentDraftsForWorkspace('/b')).toEqual({ 2: 'draft of B' })
    expect(readAgentDraftsForWorkspace('/a')).toEqual({})
    expect(readAgentChatIndexForWorkspace('/a')).toEqual({})
  })

  it('leaves workspace B as it is when a delete of A is answered after B opened', async () => {
    const deleted = deferred<{ deleted: boolean }>()
    mocks.deleteAgentSession.mockReturnValue(deleted.promise)
    const listOfB = deferred<{ items: AgentSession[] }>()
    mocks.listAgentSessions.mockImplementation(() => (mocks.listAgentSessions.mock.calls.length === 1
      ? Promise.resolve({ items: [chat(1, 'A chat')] })
      : listOfB.promise))
    writeAgentDraftForSession('/a', 1, 'draft of A')
    writeAgentDraftForSession('/b', 2, 'draft of B')
    const a = await show('/a')
    let answer: Promise<boolean> | null = null
    act(() => {
      answer = a.current.agent.deleteAgentChat(1)
    })

    const b = await show('/b')
    await act(async () => {
      deleted.resolve({ deleted: true })
      await answer
      listOfB.resolve({ items: [chat(2, 'B chat')] })
      await flushAsyncWork()
    })
    await expect(answer).resolves.toBe(true)
    expect(b.current.agent.agentSessions.map((each) => each.id)).toEqual([2])
    expect(b.current.agent.agentDrafts).toEqual({ 2: 'draft of B' })
    expect(readAgentDraftsForWorkspace('/a')).toEqual({})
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
})
