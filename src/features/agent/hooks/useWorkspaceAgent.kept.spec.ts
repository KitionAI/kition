/**
 * What the person has stays theirs when a send does not go out or a turn does not end well: a message sent as the
 * workspace is left waits in that workspace's composer, a queued message stopped before it went out is queued again,
 * Stop during the account check sends nothing, Regenerate and Edit answer for what went out, a failed turn holds the
 * queue, and a switch of agent keeps a chat whose log was not read whole.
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

const openAISettings = {
  providers: {
    openai: { enabled: true, label: 'OpenAI', baseUrl: 'https://api.openai.com/v1', apiKey: 'sk-test', discoveredModels: ['gpt-4.1'] },
  },
  models: { activeProvider: 'openai', selectedModelByProvider: { openai: 'gpt-4.1' }, preferredChatModel: '', preferredWritingModel: '' },
} as any

const hostedSettings = {
  providers: {
    kition_console: { enabled: true, label: 'Kition Cloud', baseUrl: '', apiKey: '', discoveredModels: ['gpt-5.5'] },
  },
  models: { activeProvider: 'kition_console', selectedModelByProvider: { kition_console: 'gpt-5.5' }, preferredChatModel: '', preferredWritingModel: '' },
} as any

const WORKSPACE_A = '/test/workspace-a'
const WORKSPACE_B = '/test/workspace-b'

function chat(id: number, agent = 'kition') {
  return { id, ...chatIdentity(id, 'workspace-a'), user_id: 1, title: 'Launch plan', agent, created_at: 1, updated_at: 1 }
}

const chatOfB = { ...chat(3), ...chatIdentity(3, 'workspace-b') }

/** One finished turn of a chat's log, from `seq` on: the person's message and the agent's reply. */
function exchange(message: string, reply: string, seq = 0) {
  return [
    { type: 'turn/start', turn: 1 },
    { type: 'step/start', turn: 1, step: 1 },
    { type: 'user/message', id: 'm1', content: [{ type: 'text', text: message }], source: { kind: 'user' } },
    { type: 'assistant/message', turn: 1, step: 1, content: reply, stopReason: 'completed' },
    { type: 'step/end', turn: 1, step: 1 },
    { type: 'turn/end', turn: 1, reason: 'completed' },
  ].map((body, index) => ({ seq: seq + index, at: seq + index + 1, ...body }))
}

const live = (event: object) => ({ jsonrpc: '2.0', method: 'session.event', params: { sessionId: '1', event } })

async function flushAsyncWork() {
  for (let tick = 0; tick < 4; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

function deferred<T>() {
  let resolve: (value: T) => void = () => {}
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}

/** A stream that runs until it is stopped. */
function runUntilStopped({ signal }: { signal: AbortSignal }) {
  return new Promise((_, reject) => {
    signal.addEventListener('abort', () => reject(new DOMException('Stopped', 'AbortError')))
  })
}

async function mountHook(options: Record<string, unknown> = {}) {
  const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
  const latest: { current: any } = { current: null }
  function Harness({ rootPath }: { rootPath: string }) {
    latest.current = useWorkspaceAgent({ settings: openAISettings, rootPath, onError: vi.fn(), onFeedback: vi.fn(), ...options } as any)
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
    render,
    unmount: async () => {
      await act(async () => root.unmount())
      container.remove()
    },
  }
}

async function newChat(latest: { current: any }, id: number) {
  mocks.createAgentSession.mockResolvedValueOnce(chat(id))
  await act(async () => { await latest.current.createNewAgentChat() })
}

describe('useWorkspaceAgent keeps what a send did not use', () => {
  beforeEach(() => {
    vi.resetModules()
    window.localStorage.clear()
    for (const mock of Object.values(mocks)) mock.mockReset()
    mocks.listAgents.mockResolvedValue({ items: [] })
    mocks.listAgentSessions.mockResolvedValue({ items: [] })
    mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
    mocks.cancelAgentTurn.mockResolvedValue({})
    mocks.deleteAgentSession.mockResolvedValue({})
  })

  it('keeps a message whose workspace was left before it went out in that workspace\'s composer, not the one shown', async () => {
    const { latest, render, unmount } = await mountHook()
    await newChat(latest, 1)
    await act(async () => { latest.current.setAgentDraft(1, 'Draft the launch note') })

    const reading = deferred<{ items: unknown[] }>()
    mocks.listAgentSessionEvents.mockReturnValueOnce(reading.promise)
    await act(async () => {
      latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    mocks.listAgentSessions.mockResolvedValue({ items: [chatOfB] })
    await render(WORKSPACE_B)
    await act(async () => {
      reading.resolve({ items: [] })
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.current.agentDrafts[1]).toBeUndefined()
    const kept = keptByWorkspace('kition.agent.drafts.v2')
    expect(kept['workspace-b']).toBeUndefined()
    expect(kept['workspace-a']).toEqual({ 1: 'Draft the launch note' })
    await unmount()
  })

  it('keeps a message on its way before what was typed after it when the workspace is left, and shows both on the way back', async () => {
    const account = deferred<boolean>()
    const { latest, render, unmount } = await mountHook({
      settings: hostedSettings, ensureHostedAccountReady: () => account.promise,
    })
    await newChat(latest, 1)
    await act(async () => { latest.current.setAgentDraft(1, 'Draft the launch note') })
    await act(async () => {
      latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    await act(async () => { latest.current.setAgentDraft(1, 'Then a summary') })
    await act(async () => {
      latest.current.queueAgentDraft(1)
      await flushAsyncWork()
    })
    await act(async () => { latest.current.setAgentDraft(1, 'Half a thought') })
    await render(WORKSPACE_B)
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(1)] })
    await render(WORKSPACE_A)
    await act(async () => {
      account.resolve(true)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.current.agentDrafts[1]).toBe('Draft the launch note\n\nThen a summary\n\nHalf a thought')
    await unmount()
  })

  it('sends nothing a chat queued once its workspace is left, and keeps it in that chat\'s composer', async () => {
    const account = deferred<boolean>()
    const { latest, render, unmount } = await mountHook({
      settings: hostedSettings, ensureHostedAccountReady: () => account.promise,
    })
    await newChat(latest, 1)
    await act(async () => { latest.current.setAgentDraft(1, 'Draft the launch note') })
    await act(async () => {
      latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    await act(async () => { latest.current.setAgentDraft(1, 'Then a summary') })
    await act(async () => {
      latest.current.queueAgentDraft(1)
      await flushAsyncWork()
    })
    await render(WORKSPACE_B)
    // The account answers while the other workspace is shown.
    await act(async () => {
      account.resolve(true)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.current.agentPendingUserText[1]).toBeUndefined()
    mocks.listAgentSessions.mockResolvedValue({ items: [chat(1)] })
    await render(WORKSPACE_A)
    expect(latest.current.agentDrafts[1]).toBe('Draft the launch note\n\nThen a summary')
    await unmount()
  })

  it('sends nothing when Stop comes while the account is checked, and gives the message back', async () => {
    const account = deferred<boolean>()
    const ensureHostedAccountReady = vi.fn(() => account.promise)
    const { latest, unmount } = await mountHook({ settings: hostedSettings, ensureHostedAccountReady })
    await newChat(latest, 1)
    await act(async () => { latest.current.setAgentDraft(1, 'Draft the launch note') })
    await act(async () => {
      latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    expect(ensureHostedAccountReady).toHaveBeenCalledOnce()

    await act(async () => { latest.current.stopAgentMessage(1) })
    await act(async () => {
      account.resolve(true)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.current.agentDrafts[1]).toBe('Draft the launch note')
    expect(latest.current.agentPendingUserText[1]).toBeUndefined()
    expect(latest.current.agentBusySessions.has(1)).toBe(false)
    expect(latest.current.agentSendFailures[1]).toBeUndefined()
    await unmount()
  })

  it('queues a message again when Stop comes before it went out', async () => {
    const { latest, unmount } = await mountHook()
    await newChat(latest, 1)
    mocks.streamAgentMessage.mockImplementationOnce(runUntilStopped)
    await act(async () => { latest.current.setAgentDraft(1, 'Draft the launch note') })
    await act(async () => {
      latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    await act(async () => { latest.current.setAgentDraft(1, 'Then make it shorter') })
    await act(async () => {
      latest.current.queueAgentDraft(1)
      await flushAsyncWork()
    })
    // Stop holds the queue; the queued message is then sent by hand and stopped while its log is read.
    await act(async () => {
      latest.current.stopAgentMessage(1)
      await flushAsyncWork()
    })
    const [queued] = latest.current.agentQueues[1]
    expect(queued.text).toBe('Then make it shorter')
    const reading = deferred<{ items: unknown[] }>()
    mocks.listAgentSessionEvents.mockReturnValueOnce(reading.promise)
    await act(async () => {
      latest.current.sendQueuedAgentDraft(1, queued.id)
      await flushAsyncWork()
    })
    await act(async () => { latest.current.stopAgentMessage(1) })
    await act(async () => {
      reading.resolve({ items: [] })
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(latest.current.agentQueues[1]?.map((item: { text: string }) => item.text)).toEqual(['Then make it shorter'])
    expect(latest.current.agentQueueHeld.has(1)).toBe(true)
    await unmount()
  })

  it('holds the queue after a turn that failed, though its stream ended without an error', async () => {
    const { latest, unmount } = await mountHook()
    await newChat(latest, 1)
    const failing = deferred<void>()
    mocks.streamAgentMessage.mockImplementationOnce(async ({ onNotification }: { onNotification: (n: unknown) => void }) => {
      onNotification(live({ seq: 0, at: 1, type: 'turn/start', turn: 1 }))
      onNotification(live({ seq: 1, at: 2, type: 'user/message', id: 'm1', content: [{ type: 'text', text: 'Read the brief' }], source: { kind: 'user' } }))
      await failing.promise
      onNotification(live({ seq: 2, at: 3, type: 'turn/end', turn: 1, reason: 'failed', error: 'The brief could not be read' }))
    })
    await act(async () => { latest.current.setAgentDraft(1, 'Read the brief') })
    await act(async () => {
      latest.current.sendAiComposerMessage(1)
      await flushAsyncWork()
    })
    await act(async () => { latest.current.setAgentDraft(1, 'Now apply it') })
    await act(async () => {
      latest.current.queueAgentDraft(1)
      await flushAsyncWork()
    })
    await act(async () => {
      failing.resolve()
      await flushAsyncWork()
    })

    expect(latest.current.agentSessionViews[1].turns.at(-1).end.reason).toBe('failed')
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(latest.current.agentQueueHeld.has(1)).toBe(true)
    expect(latest.current.agentQueues[1]?.map((item: { text: string }) => item.text)).toEqual(['Now apply it'])
    await unmount()
  })

  it('regenerates the turn\'s own message, not one stopped before it went out, and an Edit stopped so replaces nothing', async () => {
    const { latest, unmount } = await mountHook()
    mocks.listAgentSessionEvents.mockResolvedValueOnce({ items: exchange('Draft a launch note', 'First draft.') })
    await act(async () => { await latest.current.openAgentSession(chat(7)) })
    expect(latest.current.agentSessionViews[7].turns).toHaveLength(1)

    // A message stopped while the log is read never goes out.
    await act(async () => { latest.current.setAgentDraft(7, 'Make it shorter') })
    const reading = deferred<{ items: unknown[] }>()
    mocks.listAgentSessionEvents.mockReturnValueOnce(reading.promise)
    await act(async () => {
      latest.current.sendAiComposerMessage(7)
      await flushAsyncWork()
    })
    await act(async () => { latest.current.stopAgentMessage(7) })
    await act(async () => {
      reading.resolve({ items: [] })
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()

    // An Edit stopped so folds no turn.
    const editing = deferred<{ items: unknown[] }>()
    mocks.listAgentSessionEvents.mockReturnValueOnce(editing.promise)
    await act(async () => {
      latest.current.editAgentMessage(7, 1, 'Draft a short launch note')
      await flushAsyncWork()
    })
    await act(async () => { latest.current.stopAgentMessage(7) })
    await act(async () => {
      editing.resolve({ items: [] })
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.current.agentChatHistories[7]).toBeUndefined()

    mocks.streamAgentMessage.mockResolvedValueOnce(undefined)
    await act(async () => {
      latest.current.regenerateAgentTurn(7, 1)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(mocks.streamAgentMessage.mock.calls[0][0].content).toBe('Draft a launch note')
    expect(latest.current.agentChatHistories[7]).toEqual({ replaced: [{ from: 1, to: 1 }] })
    await unmount()
  })

  it.each([
    ['a page that is not a list of events', { items: null }],
    ['a page that skips an event', { items: [{ seq: 3, at: 4, type: 'turn/start', turn: 2 }] }],
  ])('keeps a chat on a switch of agent when its log read again brings %s', async (_, page) => {
    const { latest, unmount } = await mountHook()
    await act(async () => { await latest.current.openAgentSession(chat(5)) })
    expect(latest.current.agentSessionViews[5].turns).toEqual([])

    mocks.listAgentSessionEvents.mockResolvedValueOnce(page)
    mocks.createAgentSession.mockResolvedValueOnce(chat(6, 'codex'))
    await act(async () => {
      await latest.current.switchAgent(5, 'codex')
      await flushAsyncWork()
    })

    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()
    await unmount()
  })
})
