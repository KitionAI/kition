/**
 * Switching a chat to another agent (Start on the composer's line): what the chat's composer holds and the documents
 * attached to it go to the new chat, and the old chat is deleted only when it is unused, read again once the new chat
 * exists; and reading a session's log again after a read already under way.
 */
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { chatIdentity } from '@/features/agent/lib/__fixtures__/chatIdentity'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  createAgentSession: vi.fn(),
  deleteAgentSession: vi.fn(),
  listAgents: vi.fn(),
  listAgentSessionEvents: vi.fn(),
  listAgentSessions: vi.fn(),
  saveDesktopSettings: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: vi.fn(),
  listAgents: mocks.listAgents,
  createAgentSession: mocks.createAgentSession,
  deleteAgentSession: mocks.deleteAgentSession,
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgentSessions: mocks.listAgentSessions,
  streamAgentMessage: vi.fn(),
}))

vi.mock('@/services/desktop', () => ({
  isDesktopRuntime: () => true,
  listWorkspaceDocuments: () => Promise.resolve({ items: [] }),
}))

vi.mock('@/services/desktopSettings', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/desktopSettings')>()),
  saveDesktopSettings: mocks.saveDesktopSettings,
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

const ROOT = '/test/workspace'

function chat(id: number, agent = 'kition') {
  return { id, ...chatIdentity(id), user_id: 1, title: 'New chat', agent, created_at: 1, updated_at: 1 }
}

async function flushAsyncWork() {
  for (let tick = 0; tick < 4; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

async function mountHook(onError = vi.fn()) {
  const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
  const latest: { current: any } = { current: null }
  function Harness({ rootPath }: { rootPath: string }) {
    latest.current = useWorkspaceAgent({ settings, rootPath, onError, onFeedback: vi.fn() } as any)
    return null
  }
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(createElement(Harness, { rootPath: ROOT }))
    await flushAsyncWork()
  })
  return {
    latest,
    /** Opens another workspace in the window. */
    openWorkspace: async (rootPath: string) => {
      await act(async () => {
        root.render(createElement(Harness, { rootPath }))
        await flushAsyncWork()
      })
    },
    unmount: async () => {
      await act(async () => root.unmount())
      container.remove()
    },
  }
}

/** A promise and the function that settles it. */
function deferred<T>() {
  let resolve: (value: T) => void = () => {}
  const promise = new Promise<T>((settle) => { resolve = settle })
  return { promise, resolve }
}

/** Creates chat `id` with Kition Agent, as the sidebar does. */
async function newChat(latest: { current: any }, id: number) {
  mocks.createAgentSession.mockResolvedValueOnce(chat(id))
  await act(async () => { await latest.current.createNewAgentChat() })
}

/** Switches chat `from` to Codex; the runtime answers with chat `to`. */
async function switchToCodex(latest: { current: any }, from: number, to: number) {
  mocks.createAgentSession.mockResolvedValueOnce(chat(to, 'codex'))
  await act(async () => {
    await latest.current.switchAgent(from, 'codex')
    await flushAsyncWork()
  })
}

describe('useWorkspaceAgent switching agents', () => {
  beforeEach(() => {
    vi.resetModules()
    window.localStorage.clear()
    for (const mock of Object.values(mocks)) mock.mockReset()
    mocks.listAgents.mockResolvedValue({ items: [] })
    mocks.listAgentSessions.mockResolvedValue({ items: [] })
    mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
    mocks.deleteAgentSession.mockResolvedValue({})
    mocks.saveDesktopSettings.mockImplementation(async (next: unknown) => next)
  })

  it('moves the message, pasted texts, local sources and attached documents to the new chat, then deletes the unused one', async () => {
    const { latest, unmount } = await mountHook()
    await newChat(latest, 1)
    const source = { id: 's1', label: 'Research', root_path: '/Users/me/Research', access: 'read' as const }
    await act(async () => {
      latest.current.setAgentDraft(1, 'Summarize the brief')
      latest.current.addAgentPastedText(1, 'x'.repeat(3000))
      latest.current.addAgentLocalSource(1, source)
      latest.current.addAgentDocumentContext(1, 'Brief.md')
    })

    await switchToCodex(latest, 1, 2)

    expect(mocks.createAgentSession).toHaveBeenLastCalledWith({ agent: 'codex' })
    expect(latest.current.agentDrafts[2]).toBe('Summarize the brief')
    expect(latest.current.agentPastedTexts[2]).toEqual([expect.objectContaining({ text: 'x'.repeat(3000) })])
    expect(latest.current.agentLocalSources[2]).toEqual([source])
    expect(latest.current.resolveAgentDocumentContexts(2, 'Open.md')).toEqual(['Open.md', 'Brief.md'])
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(1, { unused: true })
    expect(latest.current.agentDrafts[1]).toBeUndefined()
    expect(latest.current.agentPastedTexts[1]).toBeUndefined()
    expect(latest.current.agentLocalSources[1]).toBeUndefined()
    // What this computer keeps of the new chat came along too.
    expect(window.localStorage.getItem('kition.agent.local-sources.v2')).toContain('/Users/me/Research')
    await unmount()
  })

  it('keeps the old chat, without a word, when the runtime knows more of it than this window', async () => {
    const onError = vi.fn()
    const { latest, unmount } = await mountHook(onError)
    await newChat(latest, 1)
    mocks.deleteAgentSession.mockResolvedValue({ deleted: false })
    onError.mockClear()
    await switchToCodex(latest, 1, 2)
    expect(latest.current.agentSessions.map((each: { id: number }) => each.id)).toEqual([2, 1])
    expect(onError.mock.calls.filter(([message]) => message)).toEqual([])
    await unmount()
  })

  it('keeps a chat that carries a branched conversation', async () => {
    const { latest, unmount } = await mountHook()
    await newChat(latest, 1)
    mocks.createAgentSession.mockResolvedValueOnce(chat(2))
    await act(async () => { await latest.current.branchAgentChat(1, 1) })
    expect(latest.current.agentChatHistories[2]?.branch).toBeDefined()

    await switchToCodex(latest, 2, 3)

    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()
    expect(latest.current.agentChatHistories[2]?.branch).toBeDefined()
    await unmount()
  })

  it('waits for a log still loading, keeps a chat whose log holds a turn or could not be read, and deletes one read empty', async () => {
    const { latest, unmount } = await mountHook()
    let release: (page: unknown) => void = () => {}
    mocks.listAgentSessionEvents.mockImplementationOnce(() => new Promise((resolve) => { release = resolve }))
    await act(async () => { void latest.current.openAgentSession(chat(5)) })

    // Start while the log is loading: the switch waits for it, and the log holds a turn.
    mocks.createAgentSession.mockResolvedValueOnce(chat(6, 'codex'))
    let switched: Promise<void> = Promise.resolve()
    await act(async () => { switched = latest.current.switchAgent(5, 'codex') })
    await act(async () => {
      release({ items: [{ seq: 0, at: 1, type: 'turn/start', turn: 1 }] })
      await switched
      await flushAsyncWork()
    })
    expect(mocks.createAgentSession).toHaveBeenCalledTimes(1)
    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()
    expect(latest.current.isAgentLocked(5)).toBe(true)

    // Its log cannot be read, when opened nor when read again for the switch.
    mocks.listAgentSessionEvents.mockRejectedValueOnce(new Error('offline')).mockRejectedValueOnce(new Error('offline'))
    await act(async () => {
      await latest.current.openAgentSession(chat(7))
      await flushAsyncWork()
    })
    await switchToCodex(latest, 7, 8)
    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()

    // A chat whose log was never read is read first.
    await switchToCodex(latest, 9, 10)
    expect(mocks.listAgentSessionEvents).toHaveBeenLastCalledWith(9, -1)
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(9, { unused: true })
    await unmount()
  })

  it('moves what the composer holds once the new chat exists, not what it held when Start was pressed', async () => {
    const { latest, unmount } = await mountHook()
    await newChat(latest, 1)
    await act(async () => { latest.current.setAgentDraft(1, 'Summarize') })
    const creating = deferred<unknown>()
    mocks.createAgentSession.mockImplementationOnce(() => creating.promise)
    let switched: Promise<void> = Promise.resolve()
    await act(async () => { switched = latest.current.switchAgent(1, 'codex') })

    // The person goes on typing and attaches a source while the new chat is made.
    const source = { id: 's1', label: 'Research', root_path: '/Users/me/Research', access: 'read' as const }
    await act(async () => {
      latest.current.setAgentDraft(1, 'Summarize the brief in three lines')
      latest.current.addAgentLocalSource(1, source)
      latest.current.addAgentDocumentContext(1, 'Brief.md')
    })
    await act(async () => {
      creating.resolve(chat(2, 'codex'))
      await switched
      await flushAsyncWork()
    })

    expect(latest.current.agentDrafts[2]).toBe('Summarize the brief in three lines')
    expect(latest.current.agentLocalSources[2]).toEqual([source])
    expect(latest.current.resolveAgentDocumentContexts(2, '')).toEqual(['Brief.md'])
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(1, { unused: true })
    await unmount()
  })

  it('keeps a document taken out of the chat out of the new chat', async () => {
    const { latest, unmount } = await mountHook()
    await newChat(latest, 1)
    await act(async () => {
      latest.current.followAgentOpenDocument('Secret.md')
      latest.current.removeAgentDocumentContext(1, 'Secret.md', 'Secret.md')
    })
    expect(latest.current.resolveAgentDocumentContexts(1, 'Secret.md')).toEqual([])

    await switchToCodex(latest, 1, 2)

    expect(latest.current.resolveAgentDocumentContexts(2, 'Secret.md')).toEqual([])
    await unmount()
  })

  it('reads a log it holds again before deleting: a turn added since keeps the chat', async () => {
    const { latest, unmount } = await mountHook()
    await act(async () => {
      await latest.current.openAgentSession(chat(5))
      await flushAsyncWork()
    })
    expect(latest.current.agentSessionViews[5].turns).toEqual([])

    // Another window sends a message in chat 5 after it was read here.
    mocks.listAgentSessionEvents.mockResolvedValueOnce({ items: [{ seq: 0, at: 1, type: 'turn/start', turn: 1 }] })
    await switchToCodex(latest, 5, 6)

    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()
    expect(latest.current.agentSessionViews[5].turns).toHaveLength(1)
    await unmount()
  })

  it('keeps a chat whose composer holds something when the agent runs in a terminal, with what it holds', async () => {
    const { latest, unmount } = await mountHook()
    await newChat(latest, 1)
    await act(async () => {
      latest.current.setAgentDraft(1, 'A long message')
      latest.current.addAgentPastedText(1, 'x'.repeat(3000))
    })
    mocks.createAgentSession.mockResolvedValueOnce(chat(2, 'claude'))
    await act(async () => {
      await latest.current.switchAgent(1, 'claude')
      await flushAsyncWork()
    })

    expect(mocks.createAgentSession).toHaveBeenLastCalledWith({ agent: 'claude' })
    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()
    expect(latest.current.agentDrafts[1]).toBe('A long message')
    expect(latest.current.agentPastedTexts[1]).toHaveLength(1)
    expect(latest.current.agentDrafts[2]).toBeUndefined()

    // An empty chat goes as before.
    await newChat(latest, 3)
    mocks.createAgentSession.mockResolvedValueOnce(chat(4, 'claude'))
    await act(async () => {
      await latest.current.switchAgent(3, 'claude')
      await flushAsyncWork()
    })
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(3, { unused: true })
    await unmount()
  })

  it('ends a switch when the workspace changes meanwhile: nothing moves into the new workspace, nothing is deleted', async () => {
    const { latest, openWorkspace, unmount } = await mountHook()
    await newChat(latest, 1)
    await act(async () => { latest.current.setAgentDraft(1, 'For the first workspace') })

    // While the new chat is made.
    const creating = deferred<unknown>()
    mocks.createAgentSession.mockImplementationOnce(() => creating.promise)
    let switched: Promise<void> = Promise.resolve()
    await act(async () => { switched = latest.current.switchAgent(1, 'codex') })
    await openWorkspace('/test/other')
    await act(async () => {
      creating.resolve(chat(2, 'codex'))
      await switched
      await flushAsyncWork()
    })
    expect(latest.current.agentDrafts[2]).toBeUndefined()
    const { keptAgentDrafts } = await import('../lib/agentComposerStore')
    expect(keptAgentDrafts.readAll([1, 2])).toEqual({ 1: 'For the first workspace' })

    // While the old chat's log is read.
    await openWorkspace(ROOT)
    const reading = deferred<unknown>()
    mocks.listAgentSessionEvents.mockImplementationOnce(() => reading.promise)
    mocks.createAgentSession.mockResolvedValueOnce(chat(10, 'codex'))
    await act(async () => { switched = latest.current.switchAgent(9, 'codex') })
    await openWorkspace('/test/other')
    await act(async () => {
      reading.resolve({ items: [] })
      await switched
      await flushAsyncWork()
    })
    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()
    await unmount()
  })
})

describe('useWorkspaceAgent reading a log again', () => {
  beforeEach(() => {
    vi.resetModules()
    window.localStorage.clear()
    for (const mock of Object.values(mocks)) mock.mockReset()
    mocks.listAgents.mockResolvedValue({ items: [] })
    mocks.listAgentSessions.mockResolvedValue({ items: [] })
  })

  it('reads after a read already under way, so events logged after it started are read', async () => {
    const { latest, unmount } = await mountHook()
    let first: (page: unknown) => void = () => {}
    mocks.listAgentSessionEvents
      .mockImplementationOnce(() => new Promise((resolve) => { first = resolve }))
      .mockResolvedValueOnce({ items: [{ seq: 0, at: 1, type: 'turn/start', turn: 1 }] })
      .mockResolvedValue({ items: [] })
    await act(async () => { void latest.current.openAgentSession(chat(4, 'claude')) })

    let reloaded: Promise<void> = Promise.resolve()
    await act(async () => { reloaded = latest.current.reloadAgentSessionEvents(4) })
    await act(async () => {
      first({ items: [] })
      await reloaded
      await flushAsyncWork()
    })

    expect(mocks.listAgentSessionEvents).toHaveBeenCalledTimes(2)
    expect(latest.current.agentSessionViews[4].turns).toHaveLength(1)
    await unmount()
  })

  it('says when the log cannot be read', async () => {
    const onError = vi.fn()
    const { latest, unmount } = await mountHook(onError)
    mocks.listAgentSessionEvents.mockRejectedValue(new Error('The runtime is not running.'))
    await act(async () => { await latest.current.reloadAgentSessionEvents(4) })
    expect(onError).toHaveBeenLastCalledWith('The runtime is not running.')
    await unmount()
  })
})
