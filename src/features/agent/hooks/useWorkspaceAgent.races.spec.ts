/**
 * Answers that come late: a chat created (or branched) in a workspace the person has left stays with that workspace,
 * and Stop pressed while a send still reads the chat's log ends the send before its message goes out. A branch keeps
 * the chat's documents as they are, the open document left out of it included.
 */
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { chatIdentity, keptByWorkspace } from '@/features/agent/lib/__fixtures__/chatIdentity'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  createAgentSession: vi.fn(),
  deleteAgentSession: vi.fn(),
  cancelAgentTurn: vi.fn(),
  listAgents: vi.fn(),
  listAgentSessionEvents: vi.fn(),
  listAgentSessions: vi.fn(),
  streamAgentMessage: vi.fn(),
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
}))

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

const settings = {
  providers: {
    openai: { enabled: true, label: 'OpenAI', baseUrl: 'https://api.openai.com/v1', apiKey: 'sk-test', discoveredModels: ['gpt-4.1'] },
  },
  models: { activeProvider: 'openai', selectedModelByProvider: { openai: 'gpt-4.1' }, preferredChatModel: '', preferredWritingModel: '' },
} as any

const WORKSPACE_A = '/test/workspace-a'
const WORKSPACE_B = '/test/workspace-b'

function chat(id: number) {
  return { id, ...chatIdentity(id, 'workspace-a'), user_id: 1, title: 'Launch plan', agent: 'kition', created_at: 1, updated_at: 1 }
}

const chatOfB = { ...chat(3), ...chatIdentity(3, 'workspace-b') }

async function flushAsyncWork() {
  for (let tick = 0; tick < 4; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

/** One finished turn of a chat's log: the person's message and the agent's reply. */
function exchange(message: string, reply: string) {
  return [
    { type: 'turn/start', turn: 1 },
    { type: 'step/start', turn: 1, step: 1 },
    { type: 'user/message', id: 'm1', content: [{ type: 'text', text: message }], source: { kind: 'user' } },
    { type: 'assistant/message', turn: 1, step: 1, content: reply, stopReason: 'completed' },
    { type: 'step/end', turn: 1, step: 1 },
    { type: 'turn/end', turn: 1, reason: 'completed' },
  ].map((body, seq) => ({ seq, at: seq + 1, ...body }))
}

function deferred<T>() {
  let resolve: (value: T) => void = () => {}
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}

async function mountHook() {
  const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
  const latest: { current: any } = { current: null }
  const onError = vi.fn()
  function Harness({ rootPath }: { rootPath: string }) {
    latest.current = useWorkspaceAgent({ settings, rootPath, onError, onFeedback: vi.fn() } as any)
    return null
  }
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  const render = async (rootPath: string) => {
    await act(async () => {
      root.render(createElement(Harness, { rootPath }))
      await flushAsyncWork()
    })
  }
  await render(WORKSPACE_A)
  return {
    latest,
    onError,
    render,
    unmount: async () => {
      await act(async () => root.unmount())
      container.remove()
    },
  }
}

describe('useWorkspaceAgent with answers that come late', () => {
  beforeEach(() => {
    vi.resetModules()
    window.localStorage.clear()
    for (const mock of Object.values(mocks)) mock.mockReset()
    mocks.listAgents.mockResolvedValue({ items: [] })
    mocks.listAgentSessions.mockResolvedValue({ items: [] })
    mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
    mocks.cancelAgentTurn.mockResolvedValue({})
  })

  it('keeps a branch created after its workspace was left with that workspace, and out of the one shown', async () => {
    const { latest, onError, render, unmount } = await mountHook()
    mocks.createAgentSession.mockResolvedValueOnce(chat(1))
    await act(async () => { await latest.current.createNewAgentChat({ documentPaths: ['Plan.md'] }) })
    // The chat holds an exchange, which the branch carries.
    mocks.listAgentSessionEvents.mockResolvedValueOnce({ items: exchange('Draft a launch note', 'First draft.') })
    await act(async () => { await latest.current.reloadAgentSessionEvents(1) })
    expect(latest.current.agentSessionViews[1].turns).toHaveLength(1)

    const creating = deferred<ReturnType<typeof chat>>()
    mocks.createAgentSession.mockReturnValueOnce(creating.promise)
    let branched: Promise<unknown> = Promise.resolve()
    await act(async () => { branched = latest.current.branchAgentChat(1, 1) })
    mocks.listAgentSessions.mockResolvedValue({ items: [chatOfB] })
    await render(WORKSPACE_B)
    let created: unknown
    await act(async () => {
      creating.resolve(chat(2))
      created = await branched
      await flushAsyncWork()
    })

    expect(created).toBeNull()
    expect(onError).not.toHaveBeenCalledWith(expect.stringMatching(/./))
    expect(latest.current.agentSessions.map((session: { id: number }) => session.id)).not.toContain(2)
    expect(latest.current.agentChatHistories[2]).toBeUndefined()
    expect(latest.current.agentSessionViews[2]).toBeUndefined()
    expect(latest.current.agentDocumentContexts[2]).toBeUndefined()
    expect(latest.current.pendingFocusedSessionId).toBeNull()
    const histories = keptByWorkspace('kition.agent.chat-history.v2')
    const documents = keptByWorkspace('kition.agent.document-contexts.v3')
    expect(Object.keys(histories)).toEqual(['workspace-a'])
    expect(Object.keys(documents)).toEqual(['workspace-a'])
    // The workspace it was branched in keeps the conversation and the documents, for when it is open again.
    expect(histories['workspace-a'][2]).toEqual({
      replaced: [],
      branch: {
        title: 'Launch plan',
        transcript: [{ role: 'user', text: 'Draft a launch note' }, { role: 'assistant', text: 'First draft.' }],
      },
    })
    expect(documents['workspace-a'][2]).toEqual({ attached: ['Plan.md'], dismissed: [] })
    await unmount()
  })

  it('keeps the open document a chat left out of a branch made while it is open, in the workspace and on this computer', async () => {
    const { keptAgentDocumentContexts } = await import('@/features/agent/lib/agentDocumentContexts')
    const { latest, unmount } = await mountHook()
    mocks.createAgentSession.mockResolvedValueOnce(chat(1)).mockResolvedValueOnce(chat(2))
    await act(async () => { await latest.current.createNewAgentChat() })
    await act(async () => {
      latest.current.followAgentOpenDocument('Secret.md')
      latest.current.removeAgentDocumentContext(1, 'Secret.md', 'Secret.md')
    })
    // The chat has no document left: not even the open one.
    expect(latest.current.resolveAgentDocumentContexts(1, 'Secret.md')).toEqual([])

    await act(async () => { await latest.current.branchAgentChat(1, 1) })

    expect(latest.current.resolveAgentDocumentContexts(2, 'Secret.md')).toEqual([])
    expect(keptAgentDocumentContexts.read(2)).toEqual({ attached: [], dismissed: ['Secret.md'] })
    await unmount()
  })

  it('drops a log read that ends once its workspace was left, and leaves the read of the one shown alone', async () => {
    const { latest, onError, render, unmount } = await mountHook()
    const reads = [deferred<{ items: unknown[] }>(), deferred<{ items: unknown[] }>()]
    for (const read of reads) mocks.listAgentSessionEvents.mockReturnValueOnce(read.promise)
    await act(async () => { void latest.current.openAgentSession(chat(1)) })
    await render(WORKSPACE_B)
    await render(WORKSPACE_A)
    await act(async () => { void latest.current.openAgentSession(chat(1)) })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(2)
    await act(async () => {
      reads[0].resolve({ items: exchange('Draft a launch note', 'First draft.') })
      await flushAsyncWork()
    })
    expect(latest.current.agentSessionViews[1]).toBeUndefined()
    // Another call joins the read that goes on.
    await act(async () => { void latest.current.openAgentSession(chat(1)) })
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(2)
    await act(async () => {
      reads[1].resolve({ items: exchange('Draft a launch note', 'Second draft.') })
      await flushAsyncWork()
    })
    expect(latest.current.agentSessionViews[1].turns).toHaveLength(1)
    expect(onError).not.toHaveBeenCalledWith(expect.stringMatching(/./))
    await unmount()
  })

  it('says nothing of a log read that failed once its workspace was left', async () => {
    const { latest, onError, render, unmount } = await mountHook()
    let fail: (reason: Error) => void = () => {}
    mocks.listAgentSessionEvents.mockReturnValueOnce(new Promise((_, reject) => { fail = reject }))
    await act(async () => { void latest.current.openAgentSession(chat(1)) })
    await render(WORKSPACE_B)
    await act(async () => {
      fail(new Error('no runtime'))
      await flushAsyncWork()
    })
    expect(onError).not.toHaveBeenCalledWith(expect.stringMatching(/./))
    await unmount()
  })

  it('stops a send whose log read is still under way: nothing is sent and the message is back in the composer', async () => {
    const { latest, unmount } = await mountHook()
    mocks.createAgentSession.mockResolvedValueOnce(chat(1))
    await act(async () => { await latest.current.createNewAgentChat() })
    await act(async () => { latest.current.setAgentDraft(1, 'Draft the launch note') })

    const reading = deferred<{ items: unknown[] }>()
    mocks.listAgentSessionEvents.mockReturnValueOnce(reading.promise)
    await act(async () => {
      void latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    expect(latest.current.agentBusySessions.has(1)).toBe(true)

    await act(async () => { latest.current.stopAgentMessage(1) })
    await act(async () => {
      reading.resolve({ items: [] })
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.current.agentBusySessions.has(1)).toBe(false)
    expect(latest.current.agentPendingUserText[1]).toBeUndefined()
    expect(latest.current.agentDrafts[1]).toBe('Draft the launch note')
    expect(latest.current.agentSendFailures[1]).toBeUndefined()

    // The next send goes out as usual.
    mocks.streamAgentMessage.mockResolvedValueOnce(undefined)
    await act(async () => {
      void latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    await unmount()
  })
})
