/**
 * What this computer keeps of a chat stays with the chat: the number the window knows it by is a row of the runtime's
 * database, and one made anew from the workspace folder gives the numbers to other chats.
 */
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, vi } from 'vitest'
import { chatIdentity } from '@/features/agent/lib/__fixtures__/chatIdentity'
import { useWorkspaceAgent } from './useWorkspaceAgent'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  createAgentSession: vi.fn(),
  listAgentSessions: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: vi.fn(),
  createAgentSession: mocks.createAgentSession,
  deleteAgentSession: vi.fn(),
  listAgents: () => Promise.resolve({ items: [] }),
  listAgentSessionEvents: () => Promise.resolve({ items: [] }),
  listAgentSessions: mocks.listAgentSessions,
  streamAgentMessage: vi.fn(),
  updateAgentSession: vi.fn(),
}))

vi.mock('@/services/desktop', () => ({
  isDesktopRuntime: () => true,
  listWorkspaceDocuments: () => Promise.resolve({ items: [] }),
}))

/** Chat `chat`, which the runtime's database has as row `id`. */
function listed(id: number, chat: number) {
  return { id, ...chatIdentity(chat), user_id: 1, title: `Chat ${chat}`, agent: 'kition', created_at: 1, updated_at: 1 }
}

const settings = { providers: {}, models: { selectedModelByProvider: {} } } as any

/** Opens the workspace at `rootPath`, whose chats are `items`, in a window of its own; `use` works in it. */
async function inWindow(rootPath: string, items: object[], use: (agent: () => any) => void | Promise<void>) {
  mocks.listAgentSessions.mockResolvedValue({ items })
  let latest: any = null
  function Harness() {
    latest = useWorkspaceAgent({ settings, rootPath, onError: vi.fn(), onFeedback: vi.fn() } as any)
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(createElement(Harness)))
  // The chats are listed, and with them what is kept of each.
  await vi.waitFor(async () => {
    await act(async () => undefined)
    expect(mocks.listAgentSessions).toHaveBeenCalled()
    expect(latest.agentSessions).toHaveLength(items.length)
  }, { timeout: 5000 })
  await use(() => latest)
  await act(async () => root.unmount())
}

const source = { id: 's1', label: 'Research', root_path: '/data/research', access: 'read' as const }
const history = { replaced: [], branch: { title: 'Plan', transcript: [{ role: 'user' as const, text: 'Draft it' }] } }

/** Chat 1 of the workspace gets a draft, a folder, a document and the conversation it was branched from. */
async function fillChat(rootPath: string) {
  mocks.createAgentSession.mockResolvedValueOnce(listed(1, 1))
  await inWindow(rootPath, [], async (agent) => {
    await act(async () => {
      await agent().createNewAgentChat({ documentPaths: ['Plan.md'], history })
    })
    act(() => {
      agent().setAgentDraft(1, 'Half a thought')
      agent().addAgentLocalSource(1, source)
    })
  })
}

function keptBy(agent: any) {
  return [agent.agentDrafts, agent.agentLocalSources, agent.agentDocumentContexts, agent.agentChatHistories]
}

beforeEach(() => {
  window.localStorage.clear()
  for (const mock of Object.values(mocks)) mock.mockReset()
})

it('gives nothing kept of a chat to the one that has its number after the database was made anew', async () => {
  await fillChat('/work/notes')
  await inWindow('/work/notes', [listed(1, 5), listed(2, 1)], (agent) => {
    expect(keptBy(agent())).toEqual([
      { 2: 'Half a thought' },
      { 2: [source] },
      { 2: { attached: ['Plan.md'], dismissed: [] } },
      { 2: history },
    ])
  })
})

it('keeps what is kept of a chat when the folder of its workspace was moved', async () => {
  await fillChat('/work/notes')
  await inWindow('/archive/notes', [listed(1, 1)], (agent) => {
    expect(keptBy(agent()).map((kept) => Object.keys(kept))).toEqual([['1'], ['1'], ['1'], ['1']])
  })
})
