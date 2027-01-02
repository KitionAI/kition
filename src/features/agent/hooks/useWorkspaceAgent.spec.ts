import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { chatIdentity, keptByWorkspace } from '@/features/agent/lib/__fixtures__/chatIdentity'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: vi.fn(),
  listAgents: vi.fn(),
  createAgentSession: vi.fn(),
  deleteAgentSession: vi.fn(),
  listAgentSessionEvents: vi.fn(),
  listAgentSessions: vi.fn(),
  streamAgentMessage: vi.fn(),
  ensurePortalAccountSessionRestored: vi.fn(),
  isDesktopRuntime: vi.fn(),
  listWorkspaceDocuments: vi.fn(),
  notifyFromAgentEvent: vi.fn(),
  saveDesktopSettings: vi.fn(),
  documentCheckpoints: vi.fn(async (): Promise<unknown[]> => []),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: mocks.answerAgentApproval,
  cancelAgentTurn: mocks.cancelAgentTurn,
  listAgents: mocks.listAgents,
  createAgentSession: mocks.createAgentSession,
  deleteAgentSession: mocks.deleteAgentSession,
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgentSessions: mocks.listAgentSessions,
  streamAgentMessage: mocks.streamAgentMessage,
}))

vi.mock('@/services/portalAccount', () => ({
  ensurePortalAccountSessionRestored: mocks.ensurePortalAccountSessionRestored,
}))

vi.mock('@/services/desktop', () => ({
  isDesktopRuntime: mocks.isDesktopRuntime,
  listWorkspaceDocuments: mocks.listWorkspaceDocuments,
}))

// Version history: the checkpoints a turn's documents keep.
vi.mock('@/features/history/public', () => ({
  documentCheckpoints: mocks.documentCheckpoints,
}))

vi.mock('@/services/desktopSettings', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/desktopSettings')>()),
  saveDesktopSettings: mocks.saveDesktopSettings,
}))

vi.mock('@/services/desktopNotifications', () => ({
  notifyFromAgentEvent: mocks.notifyFromAgentEvent,
  refreshNotificationPolicy: async () => ({ systemNotifications: true, sound: true, showTips: true }),
}))

vi.mock('@/i18n', () => ({
  getCurrentLocale: () => 'en-US',
  getLanguageNameForLocale: () => 'English',
  useTranslation: () => ({ t: (key: string) => key }),
}))

function createHostedConsoleSettings() {
  return {
    providers: {
      kition_console: {
        enabled: true,
        label: 'Kition Cloud',
        baseUrl: '',
        apiKey: '',
        discoveredModels: ['gpt-5.5'],
      },
    },
    models: {
      activeProvider: 'kition_console',
      selectedModelByProvider: {
        kition_console: 'gpt-5.5',
      },
      preferredChatModel: '',
      preferredWritingModel: '',
    },
  } as any
}

function createOpenAISettings() {
  return {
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
      selectedModelByProvider: {
        openai: 'gpt-4.1',
      },
      preferredChatModel: '',
      preferredWritingModel: '',
    },
  } as any
}

async function flushAsyncWork() {
  for (let tick = 0; tick < 3; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

function sessionRecord(id: number) {
  return {
    id,
    ...chatIdentity(id),
    user_id: 1,
    title: 'New chat',
    status: 'idle',
    created_at: '2026-12-20T00:00:00.000Z',
    updated_at: '2026-12-20T00:00:00.000Z',
  }
}

/** Mounts the hook with the options `props` gives at each render; `render` renders it again. */
async function mountWorkspaceAgent(props: () => Record<string, unknown>) {
  const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
  const state: { latest: any } = { latest: null }
  function Harness() {
    state.latest = useWorkspaceAgent({
      settings: createOpenAISettings(),
      rootPath: '/test/issue-90',
      onError: vi.fn(),
      onFeedback: vi.fn(),
      ...props(),
    } as any)
    return null
  }
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  const render = () => act(async () => {
    root.render(createElement(Harness))
    await flushAsyncWork()
  })
  await render()
  const unmount = async () => {
    await act(async () => root.unmount())
    container.remove()
  }
  return { state, render, unmount }
}

describe('useWorkspaceAgent hosted console restore', () => {
  beforeEach(() => {
    vi.resetModules()
    for (const mock of Object.values(mocks)) {
      mock.mockReset()
    }
    mocks.listWorkspaceDocuments.mockResolvedValue({ items: [] })
    mocks.listAgentSessions.mockResolvedValue({ items: [] })
    mocks.listAgents.mockResolvedValue({ items: [] })
    mocks.cancelAgentTurn.mockResolvedValue({ cancelled: true })
    mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
    mocks.streamAgentMessage.mockResolvedValue(undefined)
    mocks.isDesktopRuntime.mockReturnValue(true)
  })

  it('resumes a blocked shell command with the selected approval decision', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(Harness)))

    await act(async () => {
      latest.respondToAgentShellApproval(41, {
        call_id: 'call_21',
        kind: 'shell.approval',
        command: 'git push',
        reason: '',
        requires: 'approval',
        decision: 'prompt',
        suggested: { prefix: ['git'], decision: 'allow' },
      }, 'allow_once')
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledWith(expect.objectContaining({
      sessionId: 41,
      hideUserMessage: true,
      shellApproval: {
        call_id: 'call_21',
        decision: 'allow_once',
      },
    }))
    expect(mocks.streamAgentMessage.mock.calls[0][0].content).toContain(
      'Retry this exact command now: git push',
    )

    await act(async () => root.unmount())
    container.remove()
  })

  it('shows the user message immediately while portal restore is pending', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const settings = createHostedConsoleSettings()
    const onError = vi.fn()
    const onFeedback = vi.fn()
    let latest: any = null
    let resolveRestore: (value: unknown) => void = () => {}
    mocks.ensurePortalAccountSessionRestored.mockImplementation(() => new Promise((resolve) => {
      resolveRestore = resolve
    }))

    function Harness() {
      latest = useWorkspaceAgent({ settings, rootPath: '/test/workspace', onError, onFeedback })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(10, 'hello hosted console')
    })

    await act(async () => {
      latest.sendAiComposerMessage(10)
      await flushAsyncWork()
    })
    expect(mocks.ensurePortalAccountSessionRestored).toHaveBeenCalledTimes(1)
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.agentDrafts[10]).toBe('')
    expect(latest.agentPendingUserText[10]).toBe('hello hosted console')

    await act(async () => {
      resolveRestore({ access_token: 'portal-token' })
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(onError).toHaveBeenLastCalledWith('')

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('sends session-scoped local analysis sources with the agent turn', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(Harness)))
    await act(async () => {
      latest.addAgentLocalSource(41, {
        id: 'source-project',
        label: 'project',
        root_path: '/example/project',
        access: 'read',
      })
      latest.setAgentDraft(41, 'Analyze the selected folder')
    })
    await act(async () => {
      latest.sendAiComposerMessage(41)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledWith(expect.objectContaining({
      sessionId: 41,
      localSources: [{
        id: 'source-project',
        label: 'project',
        root_path: '/example/project',
        access: 'read',
      }],
    }))

    await act(async () => root.unmount())
    container.remove()
  })

  it('can send a newly consented folder on the same turn before state rerenders', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null
    const source = {
      id: 'source-project',
      label: 'project',
      root_path: '/example/project',
      access: 'read',
    }

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(Harness)))
    await act(async () => latest.setAgentDraft(42, 'Analyze ../project'))
    await act(async () => {
      latest.sendAiComposerMessage(42, [source])
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledWith(expect.objectContaining({
      sessionId: 42,
      localSources: [source],
    }))

    await act(async () => root.unmount())
    container.remove()
  })

  it('does not stream or insert an optimistic user message when portal restore fails', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const settings = createHostedConsoleSettings()
    const onError = vi.fn()
    const onFeedback = vi.fn()
    let latest: any = null
    mocks.ensurePortalAccountSessionRestored.mockRejectedValue(new Error('Kition Account could not be restored. Please try again.'))

    function Harness() {
      latest = useWorkspaceAgent({ settings, rootPath: '/test/workspace', onError, onFeedback })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(11, 'hello hosted console')
    })
    await act(async () => {
      latest.sendAiComposerMessage(11)
      await flushAsyncWork()
    })

    expect(mocks.ensurePortalAccountSessionRestored).toHaveBeenCalledTimes(1)
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    // The panel shows the error as a card, not a toast.
    expect(latest.agentSendFailures[11]).toMatchObject({ message: 'Kition Account could not be restored. Please try again.', turn: null })
    expect(onError).not.toHaveBeenCalledWith('Kition Account could not be restored. Please try again.')
    expect(latest.agentPendingUserText[11]).toBeUndefined()

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('silences only the optional initial session load in web preview mode', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const onError = vi.fn()
    let latest: any = null
    mocks.listAgentSessions.mockRejectedValue(new Error('runtime unavailable'))

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError,
        onFeedback: vi.fn(),
        silentInitialSessionLoad: true,
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
      await flushAsyncWork()
    })

    expect(mocks.listAgentSessions).toHaveBeenCalledTimes(1)
    expect(onError).not.toHaveBeenCalled()

    await act(async () => {
      await latest.refreshAgentSessions()
      await flushAsyncWork()
    })
    expect(onError).toHaveBeenCalledWith('runtime unavailable')

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('says that the chats of a workspace are listed once the runtime listed them, not when it could not', async () => {
    let rootPath = '/test/listed'
    mocks.listAgentSessions.mockRejectedValueOnce(new Error('The runtime is starting'))
    const { state, render, unmount } = await mountWorkspaceAgent(() => ({ rootPath }))
    expect(state.latest.agentSessionsListed).toBe(false)
    await act(async () => state.latest.refreshAgentSessions(undefined, { silent: true }))
    expect(state.latest.agentSessionsListed).toBe(true)

    mocks.listAgentSessions.mockReturnValueOnce(new Promise(() => {}))
    rootPath = '/test/listed-next'
    await render()
    expect(state.latest.agentSessionsListed).toBe(false)
    await unmount()
  })

  it('keeps a newly created session when an older list request resolves later', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null
    let resolveSessions: (value: unknown) => void = () => {}
    const session = {
      id: 42,
      user_id: 1,
      title: 'New chat',
      status: 'idle',
      created_at: '2026-08-23T00:00:00.000Z',
      updated_at: '2026-08-23T00:00:00.000Z',
    }
    mocks.listAgentSessions.mockImplementationOnce(() => new Promise((resolve) => {
      resolveSessions = resolve
    }))
    mocks.createAgentSession.mockResolvedValue(session)

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '',
        onError: vi.fn(),
        onFeedback: vi.fn(),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })

    let refreshPromise: Promise<void> | undefined
    await act(async () => {
      refreshPromise = latest.refreshAgentSessions()
      await flushAsyncWork()
    })
    await act(async () => {
      await latest.createNewAgentChat({ focusTab: true })
      await flushAsyncWork()
    })
    await act(async () => {
      resolveSessions({ items: [] })
      await refreshPromise
      await flushAsyncWork()
    })

    expect(latest.agentSessions).toEqual([session])
    expect(latest.pendingFocusedSessionId).toBe(session.id)

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('waits for the hosted account callback before streaming and resumes once', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const settings = createHostedConsoleSettings()
    const ensureHostedAccountReady = vi.fn()
    let resolveReady: (ready: boolean) => void = () => {}
    ensureHostedAccountReady.mockImplementation(() => new Promise<boolean>((resolve) => {
      resolveReady = resolve
    }))
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings,
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        ensureHostedAccountReady,
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(12, 'resume after sign-in')
    })
    await act(async () => {
      latest.sendAiComposerMessage(12)
      latest.sendAiComposerMessage(12)
      await flushAsyncWork()
    })

    expect(ensureHostedAccountReady).toHaveBeenCalledTimes(1)
    expect(mocks.ensurePortalAccountSessionRestored).not.toHaveBeenCalled()
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.agentPendingUserText[12]).toBe('resume after sign-in')

    await act(async () => {
      resolveReady(true)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(mocks.streamAgentMessage.mock.calls[0][0].content).toBe('resume after sign-in')

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('preserves the draft and does not stream when hosted sign-in is cancelled', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const settings = createHostedConsoleSettings()
    const ensureHostedAccountReady = vi.fn().mockResolvedValue(false)
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings,
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        ensureHostedAccountReady,
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(13, 'keep this draft')
    })
    await act(async () => {
      latest.sendAiComposerMessage(13)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(latest.agentDrafts[13]).toBe('keep this draft')
    expect(latest.agentPendingUserText[13]).toBeUndefined()

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('does not check the hosted account for bring-your-own providers', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const ensureHostedAccountReady = vi.fn().mockResolvedValue(true)
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        ensureHostedAccountReady,
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(14, 'use my provider')
    })
    await act(async () => {
      latest.sendAiComposerMessage(14)
      await flushAsyncWork()
    })

    expect(ensureHostedAccountReady).not.toHaveBeenCalled()
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('does not wait for workspace document discovery when a message has no mentions', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    mocks.listWorkspaceDocuments.mockImplementation(() => new Promise(() => {}))
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(16, 'hello')
    })
    await act(async () => {
      latest.sendAiComposerMessage(16)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(mocks.streamAgentMessage.mock.calls[0][0].content).toBe('hello')

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('retries a send while the stopped turn finishes releasing its session', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const busy = () => Object.assign(
      new Error('{"code":409,"message":"This session is still answering. Wait for the reply or stop it first."}'),
      { status: 409 },
    )
    mocks.streamAgentMessage
      .mockRejectedValueOnce(busy())
      .mockRejectedValueOnce(busy())
      .mockResolvedValueOnce(undefined)
    const onError = vi.fn()
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError,
        onFeedback: vi.fn(),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(16, 'send again')
    })
    await act(async () => {
      latest.sendAiComposerMessage(16)
      await new Promise((resolve) => setTimeout(resolve, 1500))
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(3)
    for (const [request] of mocks.streamAgentMessage.mock.calls) {
      expect(request.content).toBe('send again')
    }
    expect(onError.mock.calls.filter(([message]) => message)).toEqual([])
    expect(latest.agentPendingUserText[16]).toBeUndefined()

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('binds every turn to the current document without requiring an explicit mention', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        getTurnContext: () => ({
          activeDocumentPath: 'Docs/Current.md',
          activeDocumentFormat: 'markdown',
        }),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })
    await act(async () => {
      latest.setAgentDraft(15, 'What should I improve?')
    })
    await act(async () => {
      latest.sendAiComposerMessage(15)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(mocks.streamAgentMessage).toHaveBeenCalledWith(expect.objectContaining({
      activeDocumentPath: 'Docs/Current.md',
      content: 'What should I improve?',
      promptContext: expect.stringContaining(
        'This current document is a note open in Note. Read it with document_read',
      ),
      saveMarkdown: false,
    }))
    expect(mocks.streamAgentMessage.mock.calls[0][0].promptContext).toContain(
      'Change it only with note_run',
    )
    // The agent is told how its reply names an object, for the chip that goes there.
    expect(mocks.streamAgentMessage.mock.calls[0][0].promptContext).toContain('`[name](<path#objectId=ID>)`')

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })

  it('keeps a removed current document detached until the session explicitly reattaches it', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null
    const prepareActiveDocument = vi.fn().mockResolvedValue(true)

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        prepareActiveDocument,
        getTurnContext: () => ({
          activeDocumentPath: 'Docs/Current.md',
          activeDocumentFormat: 'markdown',
        }),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(Harness)))
    await act(async () => {
      latest.removeAgentDocumentContext(19, 'Docs/Current.md')
      latest.setAgentDraft(19, 'Answer without the open document')
    })
    await act(async () => {
      latest.sendAiComposerMessage(19)
      await flushAsyncWork()
    })

    expect(latest.resolveAgentDocumentContext(19, 'Docs/Current.md')).toBe('')
    expect(mocks.streamAgentMessage).toHaveBeenLastCalledWith(expect.objectContaining({
      activeDocumentPath: '',
      content: 'Answer without the open document',
      saveMarkdown: true,
    }))
    expect(mocks.streamAgentMessage.mock.calls.at(-1)?.[0].promptContext).not.toContain(
      'Current workspace document for this turn',
    )
    expect(prepareActiveDocument).not.toHaveBeenCalled()

    await act(async () => {
      latest.addAgentDocumentContext(19, 'Docs/Current.md')
      latest.setAgentDraft(19, 'Use the document again')
    })
    await act(async () => {
      latest.sendAiComposerMessage(19)
      await flushAsyncWork()
    })

    expect(latest.resolveAgentDocumentContext(19, 'Docs/Current.md')).toBe('Docs/Current.md')
    expect(mocks.streamAgentMessage).toHaveBeenLastCalledWith(expect.objectContaining({
      activeDocumentPath: 'Docs/Current.md',
      content: 'Use the document again',
      saveMarkdown: false,
    }))
    expect(prepareActiveDocument).toHaveBeenCalledOnce()

    await act(async () => root.unmount())
    container.remove()
  })

  it('retains manually attached document contexts after sending a turn', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null
    mocks.listWorkspaceDocuments.mockResolvedValue({
      items: [
        { type: 'file', path: 'Docs/Current.md', name: 'Current.md', format: 'markdown' },
        { type: 'file', path: 'Notes/Brief.md', name: 'Brief.md', format: 'markdown' },
      ],
    })

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        getTurnContext: () => ({
          activeDocumentPath: 'Docs/Current.md',
          activeDocumentFormat: 'markdown',
        }),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => {
      root.render(createElement(Harness))
      await flushAsyncWork()
    })
    await act(async () => {
      latest.addAgentDocumentContext(21, 'Notes/Brief.md', 'Docs/Current.md')
      latest.setAgentDraft(21, 'Compare these documents')
    })
    await act(async () => {
      latest.sendAiComposerMessage(21)
      await flushAsyncWork()
    })

    expect(latest.resolveAgentDocumentContexts(21, 'Docs/Current.md')).toEqual([
      'Docs/Current.md',
      'Notes/Brief.md',
    ])
    expect(latest.agentDrafts[21] || '').toBe('')
    expect(mocks.streamAgentMessage).toHaveBeenCalledWith(expect.objectContaining({
      activeDocumentPath: 'Docs/Current.md',
      content: 'Compare these documents',
      promptContext: expect.stringContaining('Notes/Brief.md'),
    }))

    await act(async () => root.unmount())
    container.remove()
  })

  // Issue #90: a new chat stored the open document as attached, so its chip stayed after another tab
  // became active and after every tab was closed.
  it('issue #90: a new chat\'s documents follow the active tab, and a document added on purpose stays', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null
    let activePath = 'Draft.md'
    mocks.createAgentSession.mockResolvedValue({
      id: 90,
      user_id: 1,
      title: 'New chat',
      status: 'idle',
      created_at: '2026-12-20T00:00:00.000Z',
      updated_at: '2026-12-20T00:00:00.000Z',
    })
    mocks.listWorkspaceDocuments.mockResolvedValue({
      items: [
        { type: 'file', path: 'Draft.md', name: 'Draft.md', format: 'markdown' },
        { type: 'file', path: 'Docs/Other.md', name: 'Other.md', format: 'markdown' },
      ],
    })

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/issue-90',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        getTurnContext: () => ({ activeDocumentPath: activePath, activeDocumentFormat: 'markdown' }),
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => {
      root.render(createElement(Harness))
      await flushAsyncWork()
    })
    // As the panel starts a chat (its first chat and New chat): the open document is not passed.
    await act(async () => {
      await latest.createNewAgentChat({ focusTab: true })
      await flushAsyncWork()
    })

    expect(latest.resolveAgentDocumentContexts(90, 'Draft.md')).toEqual(['Draft.md'])
    expect(latest.resolveAgentDocumentContexts(90, 'Docs/Other.md')).toEqual(['Docs/Other.md'])
    expect(latest.resolveAgentDocumentContexts(90, '')).toEqual([])
    expect(latest.agentDocumentContexts[90]?.attached ?? []).toEqual([])

    activePath = 'Docs/Other.md'
    await act(async () => {
      latest.setAgentDraft(90, 'What is this about?')
    })
    await act(async () => {
      latest.sendAiComposerMessage(90)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenLastCalledWith(expect.objectContaining({
      activeDocumentPath: 'Docs/Other.md',
      content: 'What is this about?',
    }))
    expect(mocks.streamAgentMessage.mock.calls.at(-1)?.[0].promptContext).not.toContain('Draft.md')

    // Added on purpose while it is the open document: it stays whatever tab is active.
    activePath = 'Draft.md'
    await act(async () => {
      latest.addAgentDocumentContext(90, 'Draft.md')
    })
    expect(latest.agentDocumentContexts[90].attached).toEqual(['Draft.md'])
    expect(latest.resolveAgentDocumentContexts(90, 'Draft.md')).toEqual(['Draft.md'])
    expect(latest.resolveAgentDocumentContexts(90, 'Docs/Other.md')).toEqual(['Docs/Other.md', 'Draft.md'])
    expect(latest.resolveAgentDocumentContexts(90, '')).toEqual(['Draft.md'])

    activePath = 'Docs/Other.md'
    await act(async () => {
      latest.setAgentDraft(90, 'Compare it with the draft')
    })
    await act(async () => {
      latest.sendAiComposerMessage(90)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenLastCalledWith(expect.objectContaining({
      activeDocumentPath: 'Docs/Other.md',
      content: 'Compare it with the draft',
      promptContext: expect.stringContaining('Draft.md'),
    }))
    expect(latest.resolveAgentDocumentContexts(90, '')).toEqual(['Draft.md'])

    await act(async () => root.unmount())
    container.remove()
  })

  // Issue #90: what a turn is about is taken when Send is pressed; a dismissed open document comes back when
  // it is opened again; equivalent paths are one document.
  it('issue #90: a send keeps the documents of the moment Send was pressed, and dismissals end with the tab', async () => {
    window.localStorage.clear()
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    let latest: any = null
    let activePath = 'Docs/Other.md'
    const turnContexts = vi.fn(() => ({ activeDocumentPath: activePath, activeDocumentFormat: 'markdown' as const }))
    // Saving the open document takes a moment; the person switches tabs meanwhile.
    const prepareActiveDocument = vi.fn(async () => {
      activePath = 'Draft.md'
      return true
    })
    mocks.createAgentSession.mockResolvedValue({
      id: 91,
      ...chatIdentity(91),
      user_id: 1,
      title: 'New chat',
      status: 'idle',
      created_at: '2026-12-20T00:00:00.000Z',
      updated_at: '2026-12-20T00:00:00.000Z',
    })
    mocks.listWorkspaceDocuments.mockResolvedValue({
      items: [
        { type: 'file', path: 'Draft.md', name: 'Draft.md', format: 'markdown' },
        { type: 'file', path: 'Docs/Other.md', name: 'Other.md', format: 'markdown' },
      ],
    })

    function Harness() {
      latest = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/issue-90-send',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        prepareActiveDocument,
        getTurnContext: turnContexts,
      })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => {
      root.render(createElement(Harness))
      await flushAsyncWork()
    })
    await act(async () => {
      await latest.createNewAgentChat({ focusTab: true })
      await flushAsyncWork()
    })

    await act(async () => {
      latest.setAgentDraft(91, 'Summarize this')
    })
    await act(async () => {
      latest.sendAiComposerMessage(91)
      await flushAsyncWork()
    })
    expect(prepareActiveDocument).toHaveBeenCalledOnce()
    expect(turnContexts).toHaveBeenCalledOnce()
    const sent = mocks.streamAgentMessage.mock.calls.at(-1)?.[0]
    expect(sent).toEqual(expect.objectContaining({ activeDocumentPath: 'Docs/Other.md', content: 'Summarize this' }))
    expect(sent.promptContext).not.toContain('Draft.md')

    // Equivalent paths are one document: no second chip.
    await act(async () => {
      latest.addAgentDocumentContext(91, 'draft.md')
    })
    expect(latest.agentDocumentContexts[91].attached).toEqual(['Draft.md'])
    expect(latest.resolveAgentDocumentContexts(91, './Draft.md')).toEqual(['Draft.md'])
    await act(async () => {
      latest.removeAgentDocumentContext(91, 'Draft.md', 'Draft.md')
    })

    // Taken out while open: it stays out while it is open, and comes back when it is opened again.
    await act(async () => {
      latest.removeAgentDocumentContext(91, 'docs\\other.md', 'Docs/Other.md')
      latest.followAgentOpenDocument('Docs/Other.md')
    })
    expect(latest.resolveAgentDocumentContexts(91, 'Docs/Other.md')).toEqual([])
    await act(async () => {
      latest.followAgentOpenDocument('')
    })
    expect(keptByWorkspace('kition.agent.document-contexts.v3'), 'nothing is kept of any chat').toEqual({})
    await act(async () => {
      latest.followAgentOpenDocument('Docs/Other.md')
    })
    expect(latest.resolveAgentDocumentContexts(91, 'Docs/Other.md')).toEqual(['Docs/Other.md'])

    await act(async () => root.unmount())
    container.remove()
  })

  // Issue #90: a chat made for one workspace finished after a switch and joined the next one.
  it('issue #90: a chat that is made after a workspace switch stays out of the next workspace', async () => {
    window.localStorage.clear()
    let rootPath = '/test/issue-90-a'
    let made: (value: unknown) => void = () => {}
    mocks.createAgentSession.mockImplementation(() => new Promise((resolve) => { made = resolve }))
    const { state, render, unmount } = await mountWorkspaceAgent(() => ({ rootPath }))

    let created: Promise<unknown> | null = null
    await act(async () => {
      created = state.latest.createNewAgentChat({ focusTab: true, documentPaths: ['Draft.md'] })
    })
    rootPath = '/test/issue-90-b'
    await render()
    await act(async () => {
      made({ ...sessionRecord(92), ...chatIdentity(92, 'issue-90-a') })
      await flushAsyncWork()
    })

    expect(await created).toBeNull()
    expect(state.latest.agentSessions).toEqual([])
    expect(state.latest.pendingFocusedSessionId).toBeNull()
    expect(state.latest.agentDocumentContexts).toEqual({})
    // Kept for the workspace it was made in, and nothing for the one shown.
    expect(keptByWorkspace('kition.agent.document-contexts.v3')).toEqual({
      'issue-90-a': { 92: { attached: ['Draft.md'], dismissed: [] } },
    })
    await unmount()
  })

  // Issue #90: a send waiting for the account went on after a switch, with the next workspace's documents.
  it('issue #90: a send that waits for the account ends when the workspace changes', async () => {
    let rootPath = '/test/issue-90-a'
    let ready: (value: boolean) => void = () => {}
    const ensureHostedAccountReady = vi.fn(() => new Promise<boolean>((resolve) => { ready = resolve }))
    const { state, render, unmount } = await mountWorkspaceAgent(() => ({
      rootPath,
      settings: createHostedConsoleSettings(),
      ensureHostedAccountReady,
      getTurnContext: () => ({ activeDocumentPath: 'Draft.md', activeDocumentFormat: 'markdown' }),
    }))
    await act(async () => {
      state.latest.setAgentDraft(93, 'Summarize this')
    })
    await act(async () => {
      state.latest.sendAiComposerMessage(93)
      await flushAsyncWork()
    })
    expect(ensureHostedAccountReady).toHaveBeenCalledOnce()

    rootPath = '/test/issue-90-b'
    await render()
    await act(async () => {
      ready(true)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(state.latest.agentDrafts[93]).toBeUndefined()
    expect(state.latest.agentPendingUserText[93] ?? '').toBe('')
    await unmount()
  })

  // Issue #90: a chat's documents went out as typed mentions, matched in any case, so `draft.png` could
  // send `Draft.png`.
  it('issue #90: a document attached to the chat is sent by its exact path', async () => {
    window.localStorage.clear()
    mocks.createAgentSession.mockResolvedValue(sessionRecord(94))
    mocks.listWorkspaceDocuments.mockResolvedValue({
      items: [
        { type: 'file', path: 'draft.png', name: 'draft.png', format: 'image' },
        { type: 'file', path: 'Draft.png', name: 'Draft.png', format: 'image' },
        { type: 'file', path: 'Docs/Other.md', name: 'Other.md', format: 'markdown' },
      ],
    })
    const { state, unmount } = await mountWorkspaceAgent(() => ({
      getTurnContext: () => ({ activeDocumentPath: 'Docs/Other.md', activeDocumentFormat: 'markdown' }),
    }))
    await act(async () => {
      await state.latest.createNewAgentChat({ focusTab: true })
      state.latest.addAgentDocumentContext(94, 'draft.png')
    })
    expect(state.latest.resolveAgentDocumentContexts(94, 'Docs/Other.md')).toEqual(['Docs/Other.md', 'draft.png'])

    await act(async () => {
      state.latest.setAgentDraft(94, 'What is in the picture?')
    })
    await act(async () => {
      state.latest.sendAiComposerMessage(94)
      await flushAsyncWork()
    })

    const sent = mocks.streamAgentMessage.mock.calls.at(-1)?.[0]
    expect(sent.activeDocumentPath).toBe('Docs/Other.md')
    expect(sent.attachmentPaths).toEqual(['draft.png'])
    await unmount()
  })

  // Issue #90: a queued message took the documents of when the queue sent it.
  it('issue #90: a queued message is about the documents of when it was queued', async () => {
    window.localStorage.clear()
    let activePath = 'Draft.md'
    let release: (value: unknown) => void = () => {}
    mocks.createAgentSession.mockResolvedValue(sessionRecord(95))
    mocks.listWorkspaceDocuments.mockResolvedValue({
      items: [
        { type: 'file', path: 'Draft.md', name: 'Draft.md', format: 'markdown' },
        { type: 'file', path: 'Docs/Other.md', name: 'Other.md', format: 'markdown' },
      ],
    })
    mocks.streamAgentMessage
      .mockImplementationOnce(() => new Promise((resolve) => { release = resolve }))
      .mockResolvedValue(undefined)
    const { state, unmount } = await mountWorkspaceAgent(() => ({
      getTurnContext: () => ({ activeDocumentPath: activePath, activeDocumentFormat: 'markdown' }),
    }))
    await act(async () => {
      await state.latest.createNewAgentChat({ focusTab: true })
      state.latest.setAgentDraft(95, 'Read it first')
    })
    await act(async () => {
      state.latest.sendAiComposerMessage(95)
      await flushAsyncWork()
    })
    await act(async () => {
      state.latest.setAgentDraft(95, 'Rewrite this')
    })
    await act(async () => {
      state.latest.queueAgentDraft(95)
      await flushAsyncWork()
    })
    // Another tab becomes active before the queue sends the message.
    activePath = 'Docs/Other.md'
    await act(async () => {
      release(undefined)
      await flushAsyncWork()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(2)
    expect(mocks.streamAgentMessage.mock.calls[1][0]).toEqual(expect.objectContaining({
      content: 'Rewrite this',
      activeDocumentPath: 'Draft.md',
    }))
    await unmount()
  })

  // Issue #90: a branch made while its chat's dismissed document was closed kept the dismissal.
  it('issue #90: a branch drops a dismissal whose document is no longer open', async () => {
    window.localStorage.clear()
    let made: (value: unknown) => void = () => {}
    mocks.createAgentSession
      .mockResolvedValueOnce(sessionRecord(96))
      .mockImplementationOnce(() => new Promise((resolve) => { made = resolve }))
    const { state, unmount } = await mountWorkspaceAgent(() => ({}))
    await act(async () => {
      await state.latest.createNewAgentChat({ focusTab: true })
      state.latest.followAgentOpenDocument('Draft.md')
    })
    await act(async () => {
      state.latest.removeAgentDocumentContext(96, 'Draft.md', 'Draft.md')
    })
    expect(state.latest.agentDocumentContexts[96].dismissed).toEqual(['Draft.md'])

    let branched: Promise<unknown> | null = null
    await act(async () => {
      branched = state.latest.branchAgentChat(96, 0)
    })
    // Another tab becomes active while the branch is being made.
    await act(async () => {
      state.latest.followAgentOpenDocument('Docs/Other.md')
    })
    await act(async () => {
      made(sessionRecord(97))
      await branched
    })

    expect(state.latest.agentDocumentContexts[97]?.dismissed ?? []).toEqual([])
    expect(state.latest.resolveAgentDocumentContexts(97, 'Draft.md')).toEqual(['Draft.md'])
    await unmount()
  })

  // Issue #90: a context that could not be read left the chat marked as sending, so no send went out again.
  it('issue #90: a send whose context cannot be read can be sent again', async () => {
    const onError = vi.fn()
    const getTurnContext = vi.fn()
      .mockRejectedValueOnce(new Error('The editor is not ready'))
      .mockResolvedValue({ activeDocumentPath: 'Draft.md', activeDocumentFormat: 'markdown' })
    const { state, unmount } = await mountWorkspaceAgent(() => ({ onError, getTurnContext }))
    await act(async () => {
      state.latest.setAgentDraft(98, 'Hello')
    })
    await act(async () => {
      state.latest.sendAiComposerMessage(98)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).not.toHaveBeenCalled()
    expect(onError).toHaveBeenCalledWith('The editor is not ready')
    expect(state.latest.agentDrafts[98]).toBe('Hello')

    await act(async () => {
      state.latest.sendAiComposerMessage(98)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledOnce()
    expect(mocks.streamAgentMessage.mock.calls[0][0].content).toBe('Hello')
    await unmount()
  })

  // Regression: agentBusySessionId used to be a single number, so a stuck
  // busy flag from session A made session B's Send silently no-op (no POST
  // and no toast — see the user report). Tracking per-session must let an
  // independent session fire concurrently while still blocking double-send
  // of the same session.
  it('allows a second session to send while another session is mid-stream', async () => {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const settings = createHostedConsoleSettings()
    const onError = vi.fn()
    const onFeedback = vi.fn()
    let latest: any = null
    // First call hangs (session A stays busy); second call resolves so
    // session B's send progresses normally.
    let releaseA: ((value: unknown) => void) | null = null
    mocks.ensurePortalAccountSessionRestored.mockResolvedValue({ access_token: 'token' })
    mocks.streamAgentMessage.mockImplementation((args: any) => {
      if (args.sessionId === 20) {
        return new Promise((resolve) => { releaseA = resolve })
      }
      return Promise.resolve(undefined)
    })

    function Harness() {
      latest = useWorkspaceAgent({ settings, rootPath: '/test/workspace', onError, onFeedback })
      return null
    }

    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
    })

    // Kick off session A's send — it hangs in streamAgentMessage.
    await act(async () => {
      latest.setAgentDraft(20, 'long-running A')
      latest.setAgentDraft(21, 'follow-up on B')
    })
    await act(async () => {
      latest.sendAiComposerMessage(20)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(latest.agentBusySessions.has(20)).toBe(true)
    expect(latest.agentBusySessions.has(21)).toBe(false)

    // Now session B sends while A is still busy. Pre-fix this was a
    // silent skip; the fix lets B's call land normally.
    await act(async () => {
      latest.sendAiComposerMessage(21)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(2)
    expect(mocks.streamAgentMessage.mock.calls[1][0].sessionId).toBe(21)

    // Session A still busy; B finished.
    expect(latest.agentBusySessions.has(20)).toBe(true)
    expect(latest.agentBusySessions.has(21)).toBe(false)

    // Drain A so the test doesn't leak a pending promise.
    await act(async () => {
      releaseA?.(undefined)
      await flushAsyncWork()
    })

    await act(async () => {
      root?.unmount()
    })
    container.remove()
  })
})

describe('useWorkspaceAgent session events', () => {
  beforeEach(() => {
    vi.resetModules()
    for (const mock of Object.values(mocks)) {
      mock.mockReset()
    }
    mocks.listWorkspaceDocuments.mockResolvedValue({ items: [] })
    mocks.listAgentSessions.mockResolvedValue({ items: [] })
    mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
    mocks.isDesktopRuntime.mockReturnValue(true)
  })

  const sessionId = 'agent:30'
  const event = (body: Record<string, unknown>) => ({ jsonrpc: '2.0', method: 'session.event', params: { sessionId, event: body } })
  const status = (value: string) => ({ jsonrpc: '2.0', method: 'session.status', params: { sessionId, status: value } })
  const frame = (body: Record<string, unknown>) => ({ jsonrpc: '2.0', method: 'agent/assistant-stream', params: { sessionId, frame: body } })
  /** A turn that writes a document and answers. */
  function turnNotifications() {
    let seq = -1
    const logged = (body: Record<string, unknown>) => {
      seq += 1
      return event({ seq, at: seq, ...body })
    }
    return [
      status('running'),
      logged({ type: 'turn/start', turn: 1 }),
      logged({ type: 'step/start', turn: 1, step: 1 }),
      logged({ type: 'user/message', content: [{ type: 'text', text: 'Plan it' }], source: { kind: 'user' } }),
      frame({ type: 'start', attemptId: 'a1', revision: 1, turn: 1, step: 1 }),
      logged({ type: 'assistant/message', content: '', stopReason: 'tool_calls', model: 'm' }),
      frame({ type: 'end', attemptId: 'a1', revision: 3, index: 1, outcome: { kind: 'committed', eventType: 'assistant/message', seq: 3 } }),
      logged({ type: 'tool/call', callId: 'd1', name: 'document_write', arguments: { path: 'Notes/plan.md' } }),
      logged({ type: 'tool/result', callId: 'd1', name: 'document_write', isError: false, content: [], value: { name: 'document_write', summary: 'Updated', output: { path: 'Notes/plan.md' } } }),
      logged({ type: 'deliverables/presented', turn: 1, callId: 'd1', files: [{ path: 'Notes/plan.md' }] }),
      logged({ type: 'step/start', turn: 1, step: 2 }),
      frame({ type: 'start', attemptId: 'a2', revision: 4, turn: 1, step: 2 }),
      frame({ type: 'chunk', attemptId: 'a2', revision: 5, index: 0, time: 2, chunk: { type: 'text-delta', index: 0, text: 'Done.' } }),
      logged({ type: 'assistant/message', content: 'Done.', stopReason: 'stop', model: 'm' }),
      frame({ type: 'end', attemptId: 'a2', revision: 6, index: 1, outcome: { kind: 'committed', eventType: 'assistant/message', seq: 8 } }),
      logged({ type: 'turn/end', turn: 1, reason: 'completed' }),
      status('idle'),
    ]
  }

  async function mountHook(options: Record<string, unknown> = {}) {
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const latest: { current: any } = { current: null }
    function Harness() {
      latest.current = useWorkspaceAgent({
        settings: createOpenAISettings(),
        rootPath: '/test/workspace',
        onError: vi.fn(),
        onFeedback: vi.fn(),
        ...options,
      } as any)
      return null
    }
    const container = document.createElement('div')
    document.body.appendChild(container)
    const root = createRoot(container)
    await act(async () => root.render(createElement(Harness)))
    return {
      latest,
      unmount: async () => {
        await act(async () => root.unmount())
        container.remove()
      },
    }
  }

  async function send(latest: { current: any }, id: number, text: string) {
    await act(async () => latest.current.setAgentDraft(id, text))
    await act(async () => {
      latest.current.sendAiComposerMessage(id)
      await flushAsyncWork()
    })
  }

  it('builds the turn from notifications and runs each effect once', async () => {
    const callbacks = {
      onWorkspaceDocumentsModified: vi.fn(),
      onWorkspaceArtifactsSaved: vi.fn(),
    }
    mocks.streamAgentMessage.mockImplementation(async (args: any) => {
      for (const notification of turnNotifications()) args.onNotification(notification)
    })
    const { latest, unmount } = await mountHook(callbacks)
    await send(latest, 30, 'Plan it')

    const view = latest.current.agentSessionViews[30]
    expect(view.cursor).toBe(9)
    expect(view.running).toBe(false)
    expect(view.turns[0]).toMatchObject({ userText: 'Plan it', reply: 'Done.', end: { reason: 'completed' } })
    expect(latest.current.agentPendingUserText[30]).toBeUndefined()
    expect(callbacks.onWorkspaceDocumentsModified).toHaveBeenCalledExactlyOnceWith(['Notes/plan.md'], 30)
    expect(latest.current.agentModifiedDocumentPaths.has('Notes/plan.md')).toBe(true)
    expect(callbacks.onWorkspaceArtifactsSaved).toHaveBeenCalledExactlyOnceWith(30)
    expect(mocks.listWorkspaceDocuments).toHaveBeenCalled()
    expect(mocks.listAgentSessions).toHaveBeenCalled()
    expect(mocks.notifyFromAgentEvent).toHaveBeenCalledWith(expect.objectContaining({ event_type: 'task.completed' }))
    // The log is read before the send and again after the stream ends.
    expect(mocks.listAgentSessionEvents.mock.calls.map(([id, after]) => [id, after])).toEqual([[30, -1], [30, 9]])
    await unmount()
  })

  describe('the AI-edit tip after the turn (Tips through this hook)', () => {
    async function mountTips() {
      const { Tips } = await import('@/features/tips/public')
      const container = document.body.appendChild(document.createElement('div'))
      const root = createRoot(container)
      await act(async () => root.render(createElement(Tips)))
      return async () => {
        await act(async () => root.unmount())
        container.remove()
      }
    }

    /** Lets the turn's check of its versions, the tip's check and the gate's quiet moment run. */
    const settle = () => act(async () => {
      for (let round = 0; round < 4; round += 1) await new Promise((resolve) => setTimeout(resolve, 200))
    })

    /** A turn that runs a command of a kit's document and saves it live, as the kit bridge answers, then answers. */
    function kitTurnNotifications() {
      const run = { path: 'Decks/Plan.kink', steps: [{ command: 'text.set' }], save: true }
      const answer = { completed: [{ command: 'text.set' }], saved: true, document: { summary: 'one page' } }
      return turnNotifications().map((notification: any) => {
        const body = notification.params?.event
        if (body?.callId !== 'd1') return notification
        if (body.type === 'tool/call') return event({ ...body, name: 'ink_run', arguments: run })
        if (body.type === 'tool/result') return event({ ...body, name: 'ink_run', value: { name: 'ink_run', summary: 'Ran 1 step', output: answer } })
        return event({ ...body, files: [{ path: run.path }] })
      })
    }

    /** The checkpoints of a document the turn saved: as it was (a save long before) and as the turn left it (the agent's, during it). */
    const KEPT = [
      { id: 'after', time: 8, origin: 'agent', version: 'v2' },
      { id: 'before', time: -60_000, origin: 'save', version: 'v1' },
    ]

    beforeEach(async () => {
      window.localStorage.clear()
      window.sessionStorage.clear()
      // Someone who first ran Kition days before this run.
      window.localStorage.setItem('kition.desktop.state.v1', JSON.stringify({ firstLaunchAt: new Date(performance.timeOrigin - 3 * 86_400_000).toISOString(), activeDays: 3, revision: 1 }))
      // A kit no build ships edits `.kink` documents; its agent tools are `ink_*`.
      const { installKitCatalog } = await import('@/lib/kitCatalog')
      installKitCatalog([{ id: 'kit.ink', name: 'Ink', engine: { module: 'ink_engine', class: 'InkFile' }, formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }], agent: { prefix: 'ink' } }])
      mocks.streamAgentMessage.mockImplementation(async (args: any) => {
        for (const notification of kitTurnNotifications()) args.onNotification(notification)
      })
    })

    it('shows once a clean turn ends whose kit write saved the document with the versions before and after it', async () => {
      mocks.documentCheckpoints.mockResolvedValue(KEPT)
      const unmountTips = await mountTips()
      const { latest, unmount } = await mountHook()
      await send(latest, 30, 'Plan it')
      await settle()
      expect(mocks.documentCheckpoints).toHaveBeenCalledWith('Decks/Plan.kink', { expectedRoot: '/test/workspace' })
      expect(document.querySelector('[data-testid="tip-card"]')?.textContent).toContain('tips.aiHistory.body')
      expect(JSON.parse(window.localStorage.getItem('kition.desktop.state.v1') ?? '{}').tips.seen).toEqual(['aiHistory'])
      await unmount()
      await unmountTips()
    })

    it('does not show when Version history keeps nothing of the turn', async () => {
      mocks.documentCheckpoints.mockResolvedValue([])
      const unmountTips = await mountTips()
      const { latest, unmount } = await mountHook()
      await send(latest, 30, 'Plan it')
      await settle()
      expect(mocks.documentCheckpoints).toHaveBeenCalled()
      expect(document.querySelector('[data-testid="tip-card"]')).toBeNull()
      await unmount()
      await unmountTips()
    })

    it('does not show for a turn whose text-file write Version history does not keep', async () => {
      mocks.documentCheckpoints.mockResolvedValue([])
      mocks.streamAgentMessage.mockImplementation(async (args: any) => {
        for (const notification of turnNotifications()) args.onNotification(notification)
      })
      const unmountTips = await mountTips()
      const { latest, unmount } = await mountHook()
      await send(latest, 30, 'Plan it')
      await settle()
      expect(mocks.documentCheckpoints).toHaveBeenCalledWith('Notes/plan.md', { expectedRoot: '/test/workspace' })
      expect(document.querySelector('[data-testid="tip-card"]')).toBeNull()
      await unmount()
      await unmountTips()
    })

    it('drops the answer read for a workspace that was switched away from meanwhile', async () => {
      let answer: (entries: unknown[]) => void = () => undefined
      mocks.documentCheckpoints.mockImplementation(() => new Promise<unknown[]>((resolve) => {
        answer = resolve
      }))
      const unmountTips = await mountTips()
      const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
      const workspace = { root: '/test/workspace' }
      const latest: { current: any } = { current: null }
      function Harness() {
        latest.current = useWorkspaceAgent({ settings: createOpenAISettings(), rootPath: workspace.root, onError: vi.fn(), onFeedback: vi.fn() } as any)
        return null
      }
      const container = document.body.appendChild(document.createElement('div'))
      const root = createRoot(container)
      await act(async () => root.render(createElement(Harness)))
      await send(latest, 30, 'Plan it')
      await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)) })
      expect(mocks.documentCheckpoints).toHaveBeenCalledWith('Decks/Plan.kink', { expectedRoot: '/test/workspace' })
      // The person opens another workspace while the turn's versions are read.
      workspace.root = '/test/other'
      await act(async () => root.render(createElement(Harness)))
      answer(KEPT)
      await settle()
      expect(document.querySelector('[data-testid="tip-card"]')).toBeNull()
      await act(async () => root.unmount())
      container.remove()
      await unmountTips()
    })
  })

  describe('the log read after Stop', () => {
    const stopMidTurn = async (args: any) => {
      for (const notification of turnNotifications().slice(0, 4)) args.onNotification(notification)
      throw Object.assign(new Error('aborted'), { name: 'AbortError' })
    }
    const waitPastResync = () => act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 1100))
    })

    it('runs a second later while the session is open', async () => {
      mocks.streamAgentMessage.mockImplementation(stopMidTurn)
      const { latest, unmount } = await mountHook()
      await send(latest, 30, 'Plan it')
      const reads = mocks.listAgentSessionEvents.mock.calls.length
      await waitPastResync()
      expect(mocks.listAgentSessionEvents.mock.calls.length).toBe(reads + 1)
      await unmount()
    })

    it('is dropped when the session is deleted', async () => {
      mocks.streamAgentMessage.mockImplementation(stopMidTurn)
      mocks.deleteAgentSession.mockResolvedValue(undefined)
      const { latest, unmount } = await mountHook()
      await send(latest, 30, 'Plan it')
      await act(async () => latest.current.deleteAgentChat(30))
      const reads = mocks.listAgentSessionEvents.mock.calls.length
      await waitPastResync()
      expect(mocks.listAgentSessionEvents.mock.calls.length).toBe(reads)
      expect(latest.current.agentSessionViews[30]).toBeUndefined()
      await unmount()
    })

    it('is dropped on unmount', async () => {
      mocks.streamAgentMessage.mockImplementation(stopMidTurn)
      const { latest, unmount } = await mountHook()
      await send(latest, 30, 'Plan it')
      await unmount()
      const reads = mocks.listAgentSessionEvents.mock.calls.length
      await waitPastResync()
      expect(mocks.listAgentSessionEvents.mock.calls.length).toBe(reads)
    })
  })

  it('shows completion as unknown when the stream ends before idle', async () => {
    const { AgentStreamInterruptedError } = await import('@/api/agentStream')
    const onError = vi.fn()
    mocks.streamAgentMessage.mockImplementation(async (args: any) => {
      for (const notification of turnNotifications().slice(0, 4)) args.onNotification(notification)
      args.onNotification(frame({ type: 'start', attemptId: 'a1', revision: 1, turn: 1, step: 1 }))
      args.onNotification(frame({ type: 'chunk', attemptId: 'a1', revision: 2, index: 0, time: 1, chunk: { type: 'text-delta', index: 0, text: 'Half' } }))
      throw new AgentStreamInterruptedError()
    })
    const { latest, unmount } = await mountHook({ onError })
    await send(latest, 30, 'Plan it')

    const turn = latest.current.agentSessionViews[30].turns[0]
    expect(turn).toMatchObject({ interrupted: true, partialReply: 'Half' })
    expect(turn.end).toBeUndefined()
    // The interrupted turn's card says the outcome is unknown; no toast repeats it.
    expect(onError.mock.calls.filter(([message]) => message)).toEqual([])
    expect(latest.current.agentSendFailures[30]).toBeUndefined()
    expect(latest.current.agentBusySessions.has(30)).toBe(false)
    await unmount()
  })

  it('keeps a send that failed before its turn as the panel\'s error card, and Retry sends it again', async () => {
    const onError = vi.fn()
    mocks.streamAgentMessage.mockRejectedValueOnce(Object.assign(new Error('Console credits are exhausted'), { status: 402 }))
    const { latest, unmount } = await mountHook({ onError })
    await send(latest, 30, 'Plan it')

    expect(latest.current.agentSendFailures[30]).toMatchObject({ content: 'Plan it', message: 'Console credits are exhausted', turn: null })
    expect(onError.mock.calls.filter(([message]) => message)).toEqual([])

    mocks.streamAgentMessage.mockImplementation(async (args: any) => {
      for (const notification of turnNotifications()) args.onNotification(notification)
    })
    await act(async () => {
      latest.current.retryAgentTurn(30, 'ignored: this run sent the message')
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenLastCalledWith(expect.objectContaining({ sessionId: 30, content: 'Plan it' }))
    expect(latest.current.agentSendFailures[30]).toBeUndefined()
    await unmount()
  })

  it('keeps a failure after the turn started on that turn', async () => {
    mocks.streamAgentMessage.mockImplementation(async (args: any) => {
      for (const notification of turnNotifications().slice(0, 4)) args.onNotification(notification)
      throw new Error('socket hang up')
    })
    const { latest, unmount } = await mountHook()
    await send(latest, 30, 'Plan it')
    expect(latest.current.agentSendFailures[30]).toMatchObject({ message: 'socket hang up', turn: 1 })
    await unmount()
  })

  it('continues an interrupted task with a short message in the same chat', async () => {
    const { latest, unmount } = await mountHook()
    await act(async () => {
      latest.current.continueAgentTurn(30)
      await flushAsyncWork()
    })
    expect(mocks.streamAgentMessage).toHaveBeenLastCalledWith(expect.objectContaining({
      sessionId: 30, content: 'Continue where you left off.', hideUserMessage: false,
    }))
    await unmount()
  })

  it('reads the log when a live event skips past the cursor', async () => {
    mocks.streamAgentMessage.mockImplementation(async (args: any) => {
      args.onNotification(event({ seq: 2, at: 3, type: 'turn/start', turn: 2 }))
    })
    const { latest, unmount } = await mountHook()
    await send(latest, 30, 'Again')
    expect(latest.current.agentSessionViews[30]?.cursor ?? -1).toBe(-1)
    // Once before the send, once for the gap (joined by the read after the stream).
    expect(mocks.listAgentSessionEvents.mock.calls.length).toBeGreaterThanOrEqual(2)
    await unmount()
  })

  it('loads a session from its log when it is opened', async () => {
    mocks.listAgentSessionEvents.mockResolvedValueOnce({
      items: [
        { seq: 0, at: 1, type: 'turn/start', turn: 1 },
        { seq: 1, at: 2, type: 'user/message', content: [{ type: 'text', text: 'Hi' }], source: { kind: 'user' } },
        { seq: 2, at: 3, type: 'turn/end', turn: 1, reason: 'completed' },
      ],
      next_after: 2,
    })
    const { latest, unmount } = await mountHook()
    await act(async () => {
      await latest.current.openAgentSession({ id: 31 })
    })
    expect(latest.current.agentSessionViews[31].turns[0].userText).toBe('Hi')
    expect(mocks.listAgentSessionEvents).toHaveBeenCalledWith(31, -1)
    await unmount()
  })
})

describe('useWorkspaceAgent with external agents', () => {
  beforeEach(() => {
    vi.resetModules()
    for (const mock of Object.values(mocks)) {
      mock.mockReset()
    }
    window.localStorage.clear()
    mocks.listWorkspaceDocuments.mockResolvedValue({ items: [] })
    mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
    mocks.streamAgentMessage.mockResolvedValue(undefined)
    mocks.isDesktopRuntime.mockReturnValue(true)
    mocks.cancelAgentTurn.mockResolvedValue({ cancelled: true })
    mocks.deleteAgentSession.mockResolvedValue({ deleted: true })
    mocks.listAgents.mockResolvedValue({
      items: [
        { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true },
        { id: 'grok', name: 'Grok', kind: 'acp', installed: true },
      ],
    })
  })

  async function mount(settings: any, sessions: any[]) {
    mocks.listAgentSessions.mockResolvedValue({ items: sessions })
    const { useWorkspaceAgent } = await import('./useWorkspaceAgent')
    const state = { latest: null as any, onError: vi.fn<(message: string) => void>() }
    function Harness() {
      state.latest = useWorkspaceAgent({
        settings,
        rootPath: '/test/workspace',
        onError: state.onError,
        onFeedback: vi.fn(),
      })
      return null
    }
    const container = document.createElement('div')
    document.body.appendChild(container)
    let root: Root | null = null
    await act(async () => {
      root = createRoot(container)
      root.render(createElement(Harness))
      await flushAsyncWork()
    })
    const unmount = async () => {
      await act(async () => root?.unmount())
      container.remove()
    }
    return { state, unmount }
  }

  it('lists the installed agents and sends to an external one without a model', async () => {
    const settings = { providers: {}, models: { activeProvider: 'openai', selectedModelByProvider: {}, preferredChatModel: '', preferredWritingModel: '' } } as any
    const { state, unmount } = await mount(settings, [{ id: 40, user_id: 1, title: 'New chat', agent: 'grok', created_at: 1, updated_at: 1 }])
    expect(state.latest.agents.map((agent: any) => agent.id)).toEqual(['kition', 'grok'])
    await act(async () => state.latest.setAgentDraft(40, 'tidy the notes'))
    await act(async () => {
      state.latest.sendAiComposerMessage(40)
      await flushAsyncWork()
    })
    expect(state.onError).not.toHaveBeenCalledWith(expect.stringContaining('configure a text model'))
    expect(mocks.streamAgentMessage).toHaveBeenCalledTimes(1)
    expect(mocks.streamAgentMessage.mock.calls[0][0]).toMatchObject({ sessionId: 40, content: 'tidy the notes', runtimeModel: undefined })
    await unmount()
  })

  it('starts a new conversation with the chosen agent, carries the draft and drops the empty one', async () => {
    mocks.createAgentSession.mockResolvedValue({ id: 51, user_id: 1, title: 'New chat', agent: 'grok', created_at: 2, updated_at: 2 })
    const { state, unmount } = await mount(createOpenAISettings(), [{ id: 50, user_id: 1, title: 'New chat', agent: 'kition', created_at: 1, updated_at: 1 }])
    await act(async () => state.latest.setAgentDraft(50, 'half a thought'))
    await act(async () => {
      await state.latest.switchAgent(50, 'grok')
    })
    expect(mocks.createAgentSession).toHaveBeenCalledWith({ agent: 'grok' })
    expect(mocks.deleteAgentSession).toHaveBeenCalledWith(50, { unused: true })
    expect(state.latest.agentDrafts[51]).toBe('half a thought')
    expect(mocks.saveDesktopSettings).toHaveBeenLastCalledWith(expect.objectContaining({ agents: { defaultAgent: 'grok' } }))
    await unmount()
  })

  it('keeps a terminal the person typed into with its agent, on this computer', async () => {
    window.localStorage.removeItem('kition.agent.usedTerminals')
    const { state, unmount } = await mount(createOpenAISettings(), [{ id: 80, user_id: 1, title: 'New chat', agent: 'claude', created_at: 1, updated_at: 1 }])
    expect(state.latest.isAgentLocked(80)).toBe(false)
    await act(async () => state.latest.markTerminalUsed(80))
    expect(state.latest.isAgentLocked(80)).toBe(true)
    expect(JSON.parse(window.localStorage.getItem('kition.agent.usedTerminals') || '[]')).toEqual([80])
    await act(async () => {
      await state.latest.switchAgent(80, 'kition')
    })
    expect(mocks.createAgentSession).not.toHaveBeenCalled()
    expect(mocks.deleteAgentSession).not.toHaveBeenCalled()
    await unmount()
    window.localStorage.removeItem('kition.agent.usedTerminals')
  })

  it('names no agent when a new conversation starts with Kition Agent', async () => {
    mocks.createAgentSession.mockResolvedValue({ id: 70, user_id: 1, title: 'New chat', agent: 'kition', created_at: 1, updated_at: 1 })
    const { state, unmount } = await mount(createOpenAISettings(), [])
    await act(async () => {
      await state.latest.createNewAgentChat()
    })
    expect(mocks.createAgentSession).toHaveBeenCalledWith({})
    await unmount()
  })

  it('stops a turn through the runtime and answers a permission request', async () => {
    mocks.answerAgentApproval.mockResolvedValue({ answered: true })
    const { state, unmount } = await mount(createOpenAISettings(), [])
    await act(async () => state.latest.stopAgentMessage(60))
    await act(async () => flushAsyncWork())
    expect(mocks.cancelAgentTurn).toHaveBeenCalledWith(60)
    await act(async () => state.latest.answerAgentPermission(60, 't1', 'yes'))
    expect(mocks.answerAgentApproval).toHaveBeenCalledWith(60, { call_id: 't1', option_id: 'yes' })
    await unmount()
  })
})
