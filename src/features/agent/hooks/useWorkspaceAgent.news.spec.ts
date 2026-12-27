/** A chat open in the window shows what another window or another computer added to it, as the list of chats tells. */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useWorkspaceAgent } from './useWorkspaceAgent'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  listAgentSessionEvents: vi.fn(),
  listAgentSessions: vi.fn(),
  streamAgentMessage: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: vi.fn(),
  createAgentSession: vi.fn(),
  deleteAgentSession: vi.fn(),
  listAgents: () => Promise.resolve({ items: [] }),
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgentSessions: mocks.listAgentSessions,
  streamAgentMessage: mocks.streamAgentMessage,
  updateAgentSession: vi.fn(),
}))

vi.mock('@/services/desktop', () => ({
  isDesktopRuntime: () => true,
  listWorkspaceDocuments: () => Promise.resolve({ items: [] }),
}))

vi.mock('@/services/desktopNotifications', () => ({ notifyFromAgentEvent: vi.fn() }))

const settings = {
  providers: {
    openai: { enabled: true, label: 'OpenAI', baseUrl: 'https://api.openai.com/v1', apiKey: 'sk-test', discoveredModels: ['gpt-4.1'] },
  },
  models: { activeProvider: 'openai', selectedModelByProvider: { openai: 'gpt-4.1' }, preferredChatModel: '', preferredWritingModel: '' },
} as any

let log: { seq: number }[] = []
let root: Root
let agent: any = null

/** The chat goes on by one exchange, whoever leads it. */
function goOn(message: string) {
  const turn = log.length / 6 + 1
  log = [...log, ...[
    { type: 'turn/start', turn },
    { type: 'step/start', turn, step: 1 },
    { type: 'user/message', content: [{ type: 'text', text: message }], source: { kind: 'user' } },
    { type: 'assistant/message', turn, step: 1, content: 'Done.', stopReason: 'completed' },
    { type: 'step/end', turn, step: 1 },
    { type: 'turn/end', turn, reason: 'completed' },
  ].map((body, index) => ({ seq: log.length + index, at: 1, ...body }))]
}

const messages = () => agent.agentSessionViews[1].turns.map((turn: { userText: string }) => turn.userText)

/** Lets the window go on until `seen` is so. */
async function until(seen: () => void | Promise<void>) {
  await vi.waitFor(async () => {
    await act(async () => undefined)
    await seen()
  }, { timeout: 5000 })
}

/** Lists the chats again; the reads that the list asks for have begun when it is there. */
const listAgain = () => act(async () => { await agent.refreshAgentSessions(undefined, { silent: true }) })
const openChat = () => act(async () => { await agent.openAgentSession({ id: 1 }) })

beforeEach(async () => {
  window.localStorage.clear()
  for (const mock of Object.values(mocks)) mock.mockReset()
  log = []
  goOn('Draft a launch note')
  mocks.listAgentSessions.mockImplementation(async () => ({
    items: [{ id: 1, user_id: 1, title: 'Launch plan', agent: 'kition', created_at: 1, updated_at: 1, last_event: log.length - 1 }],
  }))
  mocks.listAgentSessionEvents.mockImplementation(async (_id: number, after = -1) => ({ items: log.filter((event) => event.seq > after) }))
  function Harness() {
    agent = useWorkspaceAgent({ settings, rootPath: '/work/notes', onError: vi.fn(), onFeedback: vi.fn() } as any)
    return null
  }
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(createElement(Harness)))
  await until(() => expect(agent.agentSessions).toHaveLength(1))
})

afterEach(async () => act(async () => root.unmount()))

it('shows in an open chat what came to it elsewhere, and reads no chat that is as it was or not open', async () => {
  await listAgain()
  expect(mocks.listAgentSessionEvents).not.toHaveBeenCalled()
  await openChat()
  expect(messages()).toEqual(['Draft a launch note'])

  await listAgain()
  expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(1)
  goOn('And make it shorter')
  await listAgain()
  await until(() => expect(messages()).toEqual(['Draft a launch note', 'And make it shorter']))
  expect(mocks.listAgentSessionEvents).toHaveBeenLastCalledWith(1, 5)
})

it('reads on with the next list when a read failed', async () => {
  await openChat()
  goOn('And make it shorter')
  mocks.listAgentSessionEvents.mockRejectedValueOnce(new Error('no runtime'))
  await listAgain()
  expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(2)
  expect(messages()).toEqual(['Draft a launch note'])
  // The read has ended; the next list, and no later one, begins it again.
  await expect(mocks.listAgentSessionEvents.mock.results[1]!.value).rejects.toThrow('no runtime')
  await act(async () => undefined)
  await listAgain()
  await until(() => expect(messages()).toEqual(['Draft a launch note', 'And make it shorter']))
  expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(3)
})

it('leaves a chat whose turn runs here to its stream', async () => {
  await openChat()
  let finish: () => void = () => undefined
  mocks.streamAgentMessage.mockImplementation(() => new Promise<void>((resolve) => { finish = resolve }))
  act(() => agent.setAgentDraft(1, 'Translate it'))
  act(() => agent.sendAiComposerMessage(1))
  await until(() => expect(mocks.streamAgentMessage).toHaveBeenCalledOnce())
  const reads = mocks.listAgentSessionEvents.mock.calls.length
  goOn('Translate it')
  await listAgain()
  expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(reads)
  act(finish)
  await until(() => expect(messages()).toEqual(['Draft a launch note', 'Translate it']))
})

it('keeps the open chat listed when a hundred others came after it, and lets go of it once it is deleted', async () => {
  const listed = (id: number) => ({ id, user_id: 1, title: `Chat ${id}`, agent: 'kition', created_at: 1, updated_at: 1 })
  let latest = [1]
  const known = new Set([1, 2, 3])
  // As the runtime answers: the latest ones, then those the page names, as long as they are there.
  mocks.listAgentSessions.mockImplementation(async (open: number[] = []) => ({
    items: [...new Set([...latest, ...open])].filter((id) => known.has(id)).map(listed),
  }))
  const ids = () => agent.agentSessions.map((session: { id: number }) => session.id)
  await listAgain()
  await openChat()
  latest = [2, 3]
  await listAgain()
  expect(ids()).toEqual([2, 3, 1])
  expect(messages()).toEqual(['Draft a launch note'])
  known.delete(1)
  await listAgain()
  expect(ids()).toEqual([2, 3])
})
