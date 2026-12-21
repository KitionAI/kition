/**
 * The Agent pane as `WorkspaceScreen` wires it: the real `useWorkspaceAgent`, `useWorkspaceAgentPanel`,
 * `useWorkspaceAgentComposer`, `WorkspaceAgentPane`, `AgentChatPanel` and `AgentAiComposer`, with the
 * runtime API and the folder picker mocked.
 */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  createAgentSession: vi.fn(),
  listAgentSessions: vi.fn(),
  listAgentSessionEvents: vi.fn(),
  listAgents: vi.fn(),
  streamAgentMessage: vi.fn(),
  listWorkspaceDocuments: vi.fn(),
  chooseAgentAnalysisDirectory: vi.fn(),
}))

vi.mock('@/api/agent', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/api/agent')>(),
  createAgentSession: mocks.createAgentSession,
  listAgentSessions: mocks.listAgentSessions,
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgents: mocks.listAgents,
  streamAgentMessage: mocks.streamAgentMessage,
}))

vi.mock('@/services/desktop', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/services/desktop')>(),
  isDesktopRuntime: () => true,
  listWorkspaceDocuments: mocks.listWorkspaceDocuments,
  chooseAgentAnalysisDirectory: mocks.chooseAgentAnalysisDirectory,
  openExternalURL: vi.fn(),
}))

vi.mock('@/services/desktopNotifications', () => ({
  notifyFromAgentEvent: vi.fn(),
}))

vi.mock('@/features/settings/hooks/useDesktopSettings', () => ({
  useDesktopSettings: () => ({
    settings: { general: { language: 'en', debug: false } },
    update: vi.fn(),
  }),
}))

vi.mock('@/services/workspaceFiles', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/services/workspaceFiles')>(),
  resolveAgentImageURL: (url: string) => url,
}))

import { useWorkspaceAgent } from '@/features/agent/public'
import { useWorkspaceAgentComposer } from '@/features/workspace/hooks/useWorkspaceAgentComposer'
import { useWorkspaceAgentPanel } from '@/features/workspace/hooks/useWorkspaceAgentPanel'
import { WorkspaceAgentPane } from './WorkspaceAgentPane'

// The pane loads its sidebar lazily; loaded once here, it renders as soon as the pane asks for it.
await import('./WorkspaceAgentSidebar')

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

let container: HTMLDivElement
let root: Root | null = null
let panel: ReturnType<typeof useWorkspaceAgentPanel> | null = null
let openTabs: string[] = []
// The open document now, as WorkspaceScreen's turn context reads it at send time.
let openPath = ''
// The screen's error and feedback setters keep one identity across renders.
const onError = vi.fn()
const onFeedback = vi.fn()

/** The workspace's tabs: the active one is the open document; '' when every tab is closed. */
function Workspace({ activePath }: { activePath: string }) {
  const workspaceAgent = useWorkspaceAgent({
    settings,
    rootPath: '/test/issue-90-pane',
    onError,
    onFeedback,
    getTurnContext: () => ({ activeDocumentPath: openPath, activeDocumentFormat: 'markdown' }),
  })
  const agentPanel = useWorkspaceAgentPanel({
    rootPath: '/test/issue-90-pane',
    agentSessions: workspaceAgent.agentSessions,
    refreshAgentSessions: workspaceAgent.refreshAgentSessions,
    createNewAgentChat: workspaceAgent.createNewAgentChat,
    openAgentSession: workspaceAgent.openAgentSession,
    pendingFocusedSessionId: workspaceAgent.pendingFocusedSessionId,
    clearPendingFocusedSessionId: workspaceAgent.clearPendingFocusedSessionId,
    activeDocumentPath: activePath,
    followAgentOpenDocument: workspaceAgent.followAgentOpenDocument,
    agentSidebarWidth: 360,
  })
  panel = agentPanel
  const composer = useWorkspaceAgentComposer({
    activeSession: agentPanel.activeSession,
    agentDrafts: workspaceAgent.agentDrafts,
    agentLocalSources: workspaceAgent.agentLocalSources,
    addAgentLocalSource: workspaceAgent.addAgentLocalSource,
    sendAiComposerMessage: workspaceAgent.sendAiComposerMessage,
    takeAgentTurn: workspaceAgent.takeAgentTurn,
    setError: onError,
  })
  return createElement(WorkspaceAgentPane, {
    rootPath: '/test/issue-90-pane',
    agent: workspaceAgent,
    session: agentPanel.activeSession,
    activeWorkspaceTab: undefined,
    activeWorkspaceDocumentPath: activePath,
    kitionAccount: { state: { status: 'signed-out', session: null } } as any,
    kitionAccountLinks: {} as any,
    onAddLocalSource: () => void composer.addLocalAnalysisSource(),
    onSend: (sessionId: number) => void composer.sendMessage(sessionId),
    onNewChat: () => void agentPanel.createChat(),
    onOpenDocument: vi.fn(),
    onReviewModifiedArtifact: vi.fn(),
    onImportFiles: vi.fn().mockResolvedValue([]),
    openDocumentPaths: openTabs,
  })
}

async function settle() {
  for (let tick = 0; tick < 5; tick += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

async function show(activePath: string) {
  openTabs = activePath ? [activePath] : []
  openPath = activePath
  await act(async () => {
    root!.render(createElement(Workspace, { activePath }))
    await settle()
  })
}

/** New chat, as the panel's button makes one. */
async function newChat() {
  await act(async () => {
    await panel!.createChat()
    await settle()
  })
}

function chips() {
  return Array.from(container.querySelectorAll<HTMLElement>('[data-testid="agent-composer-reference"] .agent-composer-reference__name'))
    .map((chip) => chip.title)
}

/** Types `text` into the message box, as a person does: the caret ends after it. */
async function typeDraft(text: string) {
  const textarea = container.querySelector<HTMLTextAreaElement>('[data-testid="agent-composer-input"]')!
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(textarea, text)
    textarea.setSelectionRange(text.length, text.length)
    textarea.dispatchEvent(new Event('input', { bubbles: true }))
    await settle()
  })
}

beforeEach(() => {
  window.localStorage.clear()
  for (const mock of Object.values(mocks)) mock.mockReset()
  const session = {
    id: 91,
    user_id: 1,
    title: 'New chat',
    status: 'idle',
    created_at: '2026-12-20T00:00:00.000Z',
    updated_at: '2026-12-20T00:00:00.000Z',
  }
  mocks.createAgentSession.mockResolvedValue(session)
  // The runtime lists the chat once it is made.
  mocks.listAgentSessions.mockImplementation(async () => ({
    items: mocks.createAgentSession.mock.calls.length ? [session] : [],
  }))
  mocks.listAgentSessionEvents.mockResolvedValue({ items: [] })
  mocks.listAgents.mockResolvedValue({ items: [] })
  mocks.streamAgentMessage.mockResolvedValue(undefined)
  mocks.listWorkspaceDocuments.mockResolvedValue({
    items: [
      { type: 'file', path: 'Draft.md', name: 'Draft.md', title: 'Draft', format: 'markdown' },
      { type: 'file', path: 'Docs/Other.md', name: 'Other.md', title: 'Other', format: 'markdown' },
    ],
  })
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  panel = null
  container.remove()
})

// Issue #90: the chip kept naming the document that was open when the chat started.
describe('the Agent pane follows the open document (issue #90)', () => {
  it('issue #90: chips follow the tabs, @ and + add the open document on purpose, and a send carries the chips', async () => {
    await show('Draft.md')
    await newChat()
    expect(chips()).toEqual(['Draft.md'])

    // Another tab becomes active: the chip follows it.
    await show('Docs/Other.md')
    expect(chips()).toEqual(['Docs/Other.md'])

    // × takes the open document out while it is open; opened again later, it is back.
    await act(async () => {
      container.querySelector<HTMLButtonElement>('.agent-composer-reference__remove')?.click()
      await settle()
    })
    expect(chips()).toEqual([])
    await show('Draft.md')
    expect(chips()).toEqual(['Draft.md'])
    await show('Docs/Other.md')
    expect(chips()).toEqual(['Docs/Other.md'])

    // @ offers the open document as not attached yet, and adds it on purpose.
    await typeDraft('@')
    const row = container.querySelector<HTMLElement>('[data-mention-path="Docs/Other.md"]')
    expect(row?.classList.contains('is-attached')).toBe(false)
    await act(async () => {
      row?.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
      await settle()
    })
    await typeDraft('')
    await show('Draft.md')
    expect(chips()).toEqual(['Draft.md', 'Docs/Other.md'])

    // Every tab closed: only what was added on purpose stays.
    await show('')
    expect(chips()).toEqual(['Docs/Other.md'])

    // + adds the open document on purpose; it then stays after its tab is closed.
    await show('Draft.md')
    await act(async () => {
      container.querySelector<HTMLButtonElement>('.agent-context-add__trigger')?.click()
      await settle()
    })
    const addCurrent = Array.from(container.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'))
      .find((item) => item.textContent?.includes('Draft'))
    expect(addCurrent?.disabled).toBe(false)
    await act(async () => {
      addCurrent?.click()
      await settle()
    })
    await show('')
    expect(chips()).toEqual(['Docs/Other.md', 'Draft.md'])

    // A send carries the chips.
    await typeDraft('Compare them')
    await act(async () => {
      container.querySelector<HTMLButtonElement>('.agent-ai-send')?.click()
      await settle()
    })
    expect(mocks.streamAgentMessage).toHaveBeenCalledOnce()
    const sent = mocks.streamAgentMessage.mock.calls[0][0]
    expect(sent.content).toBe('Compare them')
    expect(sent.activeDocumentPath).toBe('Docs/Other.md')
    expect(sent.promptContext).toContain('Draft.md')
  })

  it('issue #90: a send that asks for a folder is about the document open when Send was pressed', async () => {
    const folder = { id: 'source-reports', label: 'reports', root_path: '/data/reports', access: 'read' as const }
    let choose: (value: unknown) => void = () => {}
    mocks.chooseAgentAnalysisDirectory.mockImplementation(() => new Promise((resolve) => { choose = resolve }))
    await show('Draft.md')
    await newChat()

    await typeDraft('Compare this with /data/reports')
    await act(async () => {
      container.querySelector<HTMLButtonElement>('.agent-ai-send')?.click()
      await settle()
    })
    expect(mocks.chooseAgentAnalysisDirectory).toHaveBeenCalledWith('/data/reports')
    // Another tab becomes active while the folder is being chosen.
    await show('Docs/Other.md')
    await act(async () => {
      choose(folder)
      await settle()
    })

    expect(mocks.streamAgentMessage).toHaveBeenCalledOnce()
    const sent = mocks.streamAgentMessage.mock.calls[0][0]
    expect(sent.content).toBe('Compare this with /data/reports')
    expect(sent.activeDocumentPath).toBe('Draft.md')
    expect(sent.localSources).toEqual([folder])
  })
})
