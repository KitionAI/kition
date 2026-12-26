import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { chatIdentity } from '@/features/agent/lib/__fixtures__/chatIdentity'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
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
  createAgentSession: vi.fn(),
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

async function flushAsyncWork() {
  for (let tick = 0; tick < 4; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

function chat(id: number) {
  return { id, ...chatIdentity(id), user_id: 1, title: 'New chat', agent: 'kition', created_at: 1, updated_at: 1 }
}

/** A stream that stays open until `finish` (a clean end) or `abort` (Stop). */
function openTurns() {
  const turns: { content: string; finish: () => void; abort: () => void }[] = []
  mocks.streamAgentMessage.mockImplementation((args: any) => new Promise<void>((resolve, reject) => {
    const abort = () => reject(Object.assign(new Error('aborted'), { name: 'AbortError' }))
    args.signal?.addEventListener('abort', abort)
    turns.push({ content: args.content, finish: () => resolve(), abort })
  }))
  return turns
}

async function mountHook(rootPath = '/test/workspace') {
  const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
  const latest: { current: any } = { current: null }
  function Harness({ folder }: { folder: string }) {
    latest.current = useWorkspaceAgent({ settings, rootPath: folder, onError: vi.fn(), onFeedback: vi.fn() } as any)
    return null
  }
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  const show = (folder: string) => act(async () => {
    root.render(createElement(Harness, { folder }))
    await flushAsyncWork()
  })
  await show(rootPath)
  return {
    latest,
    /** Another workspace in the same window. */
    show,
    unmount: async () => {
      await act(async () => root.unmount())
      container.remove()
    },
  }
}

async function typeAndSend(latest: { current: any }, id: number, text: string) {
  await act(async () => latest.current.setAgentDraft(id, text))
  await act(async () => {
    latest.current.sendAiComposerMessage(id)
    await flushAsyncWork()
  })
}

async function typeAndQueue(latest: { current: any }, id: number, text: string, next = false) {
  await act(async () => latest.current.setAgentDraft(id, text))
  await act(async () => latest.current.queueAgentDraft(id, { next }))
}

describe('useWorkspaceAgent composer queue', () => {
  beforeEach(() => {
    vi.resetModules()
    for (const mock of Object.values(mocks)) mock.mockReset()
    mocks.listAgentSessions.mockResolvedValue({ items: [7, 8, 9].map(chat) })
    mocks.listAgents.mockResolvedValue({ items: [] })
    mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
    mocks.cancelAgentTurn.mockResolvedValue({ cancelled: true })
    window.localStorage.clear()
  })

  it('keeps what was queued and pasted when the workspace is left, in the composer it comes back to', async () => {
    openTurns()
    const { latest, show, unmount } = await mountHook('/test/a')
    await typeAndSend(latest, 7, 'Write the outline')
    await typeAndQueue(latest, 7, 'Then add a summary')
    await typeAndQueue(latest, 7, 'And a title')
    await act(async () => latest.current.setAgentDraft(7, 'Half a thought'))
    await act(async () => latest.current.addAgentPastedText(9, 'A long text'))
    mocks.listAgentSessions.mockResolvedValue({ items: [] })
    await show('/test/b')
    expect(latest.current.agentQueues).toEqual({})
    expect(latest.current.agentDrafts).toEqual({})
    mocks.listAgentSessions.mockResolvedValue({ items: [7, 9].map(chat) })
    await show('/test/a')
    // Nothing is sent by itself: the person reads it first.
    expect(latest.current.agentQueues).toEqual({})
    expect(latest.current.agentDrafts[7]).toBe('Then add a summary\n\nAnd a title\n\nHalf a thought')
    expect(latest.current.agentDrafts[9]).toContain('A long text')
    await unmount()
  })

  it('queues what is typed while the agent works and sends it when the turn ends; ⌘↩ puts a message first', async () => {
    const turns = openTurns()
    const { latest, unmount } = await mountHook()
    await typeAndSend(latest, 7, 'Write the outline')
    expect(latest.current.agentBusySessions.has(7)).toBe(true)

    await typeAndQueue(latest, 7, 'Then add a summary')
    await typeAndQueue(latest, 7, 'Use British spelling', true)
    expect(latest.current.agentDrafts[7]).toBe('')
    expect(latest.current.agentQueues[7].map((item: any) => item.text)).toEqual(['Use British spelling', 'Then add a summary'])
    expect(turns).toHaveLength(1)

    // No runtime takes a message during a turn: the steered one goes first when the turn ends.
    await act(async () => {
      turns[0].finish()
      await flushAsyncWork()
    })
    expect(turns.map((turn) => turn.content)).toEqual(['Write the outline', 'Use British spelling'])
    expect(latest.current.agentQueues[7].map((item: any) => item.text)).toEqual(['Then add a summary'])

    await act(async () => {
      turns[1].finish()
      await flushAsyncWork()
    })
    expect(turns.map((turn) => turn.content)).toEqual(['Write the outline', 'Use British spelling', 'Then add a summary'])
    expect(latest.current.agentQueues[7]).toBeUndefined()
    await act(async () => {
      turns[2].finish()
      await flushAsyncWork()
    })
    await unmount()
  })

  it('edits and removes queued messages', async () => {
    const turns = openTurns()
    const { latest, unmount } = await mountHook()
    await typeAndSend(latest, 7, 'Write the outline')
    await typeAndQueue(latest, 7, 'First')
    await typeAndQueue(latest, 7, 'Second')
    const [first, second] = latest.current.agentQueues[7]
    await act(async () => latest.current.editQueuedAgentDraft(7, first.id, 'First, edited'))
    await act(async () => latest.current.removeQueuedAgentDraft(7, second.id))
    expect(latest.current.agentQueues[7].map((item: any) => item.text)).toEqual(['First, edited'])
    await act(async () => {
      turns[0].finish()
      await flushAsyncWork()
    })
    expect(turns.map((turn) => turn.content)).toEqual(['Write the outline', 'First, edited'])
    await act(async () => {
      turns[1].finish()
      await flushAsyncWork()
    })
    await unmount()
  })

  it('holds the queue after Stop until the person sends one', async () => {
    const turns = openTurns()
    const { latest, unmount } = await mountHook()
    await typeAndSend(latest, 7, 'Write the outline')
    await typeAndQueue(latest, 7, 'Then add a summary')
    await act(async () => {
      latest.current.stopAgentMessage(7)
      await flushAsyncWork()
    })
    expect(latest.current.agentBusySessions.has(7)).toBe(false)
    expect(latest.current.agentQueueHeld.has(7)).toBe(true)
    expect(turns).toHaveLength(1)
    expect(latest.current.agentQueues[7]).toHaveLength(1)

    await act(async () => {
      latest.current.sendQueuedAgentDraft(7, latest.current.agentQueues[7][0].id)
      await flushAsyncWork()
    })
    expect(turns.map((turn) => turn.content)).toEqual(['Write the outline', 'Then add a summary'])
    expect(latest.current.agentQueueHeld.has(7)).toBe(false)
    await act(async () => {
      turns[1].finish()
      await flushAsyncWork()
    })
    await unmount()
  })

  it('sends a pasted text after the typed message, and keeps each chat its own draft', async () => {
    const turns = openTurns()
    const { latest, unmount } = await mountHook()
    await act(async () => {
      latest.current.setAgentDraft(7, 'Summarize this')
      latest.current.setAgentDraft(8, 'Another chat')
      latest.current.addAgentPastedText(7, 'Long text '.repeat(250))
    })
    expect(latest.current.agentPastedTexts[7]).toHaveLength(1)
    await act(async () => {
      latest.current.sendAiComposerMessage(7)
      await flushAsyncWork()
    })
    expect(turns[0].content).toBe(`Summarize this\n\n${'Long text '.repeat(250).trim()}`)
    expect(latest.current.agentPastedTexts[7]).toBeUndefined()
    expect(latest.current.agentDrafts[8]).toBe('Another chat')
    await act(async () => {
      turns[0].finish()
      await flushAsyncWork()
    })
    await unmount()

    // The unsent draft of the other chat is there when the workspace opens again.
    const reopened = await mountHook()
    expect(reopened.latest.current.agentDrafts).toEqual({ 8: 'Another chat' })
    await reopened.unmount()
  })
})
