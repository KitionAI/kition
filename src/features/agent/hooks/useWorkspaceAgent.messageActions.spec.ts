import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { chatIdentity } from '@/features/agent/lib/__fixtures__/chatIdentity'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  createAgentSession: vi.fn(),
  listAgents: vi.fn(),
  listAgentSessionEvents: vi.fn(),
  listAgentSessions: vi.fn(),
  streamAgentMessage: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: vi.fn(),
  listAgents: mocks.listAgents,
  createAgentSession: mocks.createAgentSession,
  deleteAgentSession: vi.fn(),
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

const ROOT = '/test/workspace'

/** The log of session 7: two finished turns. */
function logOf(turns: [string, string][]) {
  let seq = 0
  return turns.flatMap(([message, reply], index) => {
    const turn = index + 1
    return [
      { type: 'turn/start', turn },
      { type: 'step/start', turn, step: 1 },
      { type: 'user/message', content: [{ type: 'text', text: message }], source: { kind: 'user' } },
      { type: 'assistant/message', turn, step: 1, content: reply, stopReason: 'completed' },
      { type: 'step/end', turn, step: 1 },
      { type: 'turn/end', turn, reason: 'completed' },
    ]
  }).map((body) => ({ seq: seq++, at: seq, ...body }))
}

async function flushAsyncWork() {
  for (let tick = 0; tick < 4; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

async function mountHook() {
  const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
  const latest: { current: any } = { current: null }
  function Harness() {
    latest.current = useWorkspaceAgent({ settings, rootPath: ROOT, onError: vi.fn(), onFeedback: vi.fn() } as any)
    return null
  }
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  await act(async () => root.render(createElement(Harness)))
  await act(flushAsyncWork)
  await act(async () => {
    await latest.current.openAgentSession({ id: 7 })
  })
  return {
    latest,
    unmount: async () => {
      await act(async () => root.unmount())
      container.remove()
    },
  }
}

describe('useWorkspaceAgent message actions', () => {
  beforeEach(() => {
    vi.resetModules()
    for (const mock of Object.values(mocks)) mock.mockReset()
    window.localStorage.clear()
    const log = logOf([['Draft a launch note', 'First draft.'], ['Make it shorter', 'Shorter draft.']])
    mocks.listAgentSessions.mockResolvedValue({ items: [{ id: 7, ...chatIdentity(7), user_id: 1, title: 'Launch plan', agent: 'kition', created_at: 1, updated_at: 1 }] })
    mocks.listAgents.mockResolvedValue({ items: [] })
    mocks.listAgentSessionEvents.mockImplementation((sessionId: number, after = -1) => Promise.resolve({
      items: sessionId === 7 ? log.filter((event) => event.seq > after) : [],
    }))
    mocks.streamAgentMessage.mockResolvedValue(undefined)
  })

  it('Regenerate sends the turn\'s message again in the same chat and folds that turn and the later ones', async () => {
    const { latest, unmount } = await mountHook()
    expect(latest.current.agentSessionViews[7].turns).toHaveLength(2)
    await act(async () => {
      latest.current.regenerateAgentTurn(7, 1)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    const request = mocks.streamAgentMessage.mock.calls[0][0]
    expect(request.sessionId).toBe(7)
    expect(request.content).toBe('Draft a launch note')
    expect(request.promptContext).toContain('disregard them and the replies to them:\n- Draft a launch note\n- Make it shorter')
    expect(latest.current.agentChatHistories[7]).toEqual({ replaced: [{ from: 1, to: 2 }] })
    // It is kept on this computer.
    const { keptAgentChatHistories } = await import('../lib/agentChatHistory')
    expect(keptAgentChatHistories.read(7)).toEqual({ replaced: [{ from: 1, to: 2 }] })
    await unmount()
  })

  it('Edit and resend sends the edited text in place of the turn and those after it', async () => {
    const { latest, unmount } = await mountHook()
    await act(async () => {
      latest.current.editAgentMessage(7, 2, '  Make it two sentences  ')
      await flushAsyncWork()
    })
    const request = mocks.streamAgentMessage.mock.calls[0][0]
    expect(request.content).toBe('Make it two sentences')
    expect(latest.current.agentChatHistories[7]).toEqual({ replaced: [{ from: 2, to: 2 }] })
    expect(request.promptContext).toContain('- Make it shorter')
    expect(request.promptContext).not.toContain('- Draft a launch note')
    await unmount()
  })

  it('does nothing for a turn the chat does not have or an empty edit', async () => {
    const { latest, unmount } = await mountHook()
    await act(async () => {
      latest.current.editAgentMessage(7, 9, 'Hello')
      latest.current.editAgentMessage(7, 1, '   ')
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.current.agentChatHistories[7]).toBeUndefined()
    await unmount()
  })

  it('Branch opens a new chat with the same agent carrying the conversation up to the turn, sent with its messages', async () => {
    mocks.createAgentSession.mockResolvedValue({ id: 9, user_id: 1, title: 'New chat', agent: 'kition', created_at: 2, updated_at: 2 })
    const { latest, unmount } = await mountHook()
    await act(async () => {
      await latest.current.branchAgentChat(7, 1)
    })
    expect(mocks.createAgentSession).toHaveBeenCalledExactlyOnceWith({})
    expect(latest.current.pendingFocusedSessionId).toBe(9)
    expect(latest.current.agentChatHistories[9]).toEqual({
      replaced: [],
      branch: {
        title: 'Launch plan',
        transcript: [{ role: 'user', text: 'Draft a launch note' }, { role: 'assistant', text: 'First draft.' }],
      },
    })

    await act(async () => latest.current.setAgentDraft(9, 'Now a version for the blog'))
    await act(async () => {
      latest.current.sendAiComposerMessage(9)
      await flushAsyncWork()
    })
    const request = mocks.streamAgentMessage.mock.calls[0][0]
    expect(request.sessionId).toBe(9)
    expect(request.content).toBe('Now a version for the blog')
    expect(request.promptContext).toContain('<conversation>\nUser: Draft a launch note\n\nAssistant: First draft.\n</conversation>')
    expect(request.promptContext).not.toContain('Make it shorter')
    await unmount()
  })
})
