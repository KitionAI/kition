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

async function settled(work: () => void) {
  await act(async () => {
    work()
    for (let tick = 0; tick < 4; tick += 1) await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

const listAgain = () => settled(() => { void agent.refreshAgentSessions(undefined, { silent: true }) })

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
  await settled(() => root.render(createElement(Harness)))
})

afterEach(async () => act(async () => root.unmount()))

it('shows in an open chat what came to it elsewhere, and reads no chat that is as it was or not open', async () => {
  await listAgain()
  expect(mocks.listAgentSessionEvents).not.toHaveBeenCalled()
  await settled(() => { void agent.openAgentSession({ id: 1 }) })
  expect(messages()).toEqual(['Draft a launch note'])

  await listAgain()
  expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(1)
  goOn('And make it shorter')
  await listAgain()
  expect(messages()).toEqual(['Draft a launch note', 'And make it shorter'])
  expect(mocks.listAgentSessionEvents).toHaveBeenLastCalledWith(1, 5)
})

it('reads on with the next list when a read failed', async () => {
  await settled(() => { void agent.openAgentSession({ id: 1 }) })
  goOn('And make it shorter')
  mocks.listAgentSessionEvents.mockRejectedValueOnce(new Error('no runtime'))
  await listAgain()
  expect(messages()).toEqual(['Draft a launch note'])
  await listAgain()
  expect(messages()).toEqual(['Draft a launch note', 'And make it shorter'])
})

it('leaves a chat whose turn runs here to its stream', async () => {
  await settled(() => { void agent.openAgentSession({ id: 1 }) })
  let finish: () => void = () => undefined
  mocks.streamAgentMessage.mockImplementation(() => new Promise<void>((resolve) => { finish = resolve }))
  await settled(() => agent.setAgentDraft(1, 'Translate it'))
  await settled(() => agent.sendAiComposerMessage(1))
  expect(mocks.streamAgentMessage).toHaveBeenCalledOnce()
  const reads = mocks.listAgentSessionEvents.mock.calls.length
  goOn('Translate it')
  await listAgain()
  expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(reads)
  await settled(finish)
  expect(messages()).toEqual(['Draft a launch note', 'Translate it'])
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
  await settled(() => { void agent.openAgentSession({ id: 1 }) })
  latest = [2, 3]
  await listAgain()
  expect(ids()).toEqual([2, 3, 1])
  expect(messages()).toEqual(['Draft a launch note'])
  known.delete(1)
  await listAgain()
  expect(ids()).toEqual([2, 3])
})
