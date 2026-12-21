/**
 * A terminal session in the Agent pane as `WorkspaceScreen` wires it (the real `useWorkspaceAgent`,
 * `WorkspaceAgentPane`, `WorkspaceAgentSidebar` and `AgentTerminalPanel`): its log is empty when it opens, the
 * runtime logs the agent's kit writes while it runs (`crates/kition-agent/src/terminals.rs`), and once the agent
 * exits the pane reads the log again and shows the changes card.
 */
import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  streamAgentTerminal: vi.fn(),
  listAgentSessionEvents: vi.fn(),
}))

vi.mock('@/api/agent', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/api/agent')>(),
  createAgentSession: vi.fn(),
  deleteAgentSession: vi.fn(),
  listAgents: vi.fn(async () => ({
    items: [
      { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true },
      { id: 'claude', name: 'Claude Code', kind: 'terminal', installed: true },
    ],
  })),
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgentSessions: vi.fn(async () => ({ items: [] })),
  streamAgentMessage: vi.fn(),
}))
vi.mock('@/services/desktop', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/services/desktop')>(),
  isDesktopRuntime: () => true,
  listWorkspaceDocuments: () => Promise.resolve({ items: [] }),
  openExternalURL: vi.fn(),
}))
vi.mock('@/services/desktopNotifications', () => ({ notifyFromAgentEvent: vi.fn() }))
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    cols = 80
    rows = 24
    options: Record<string, unknown> = {}
    loadAddon() {}
    open() {}
    write() {}
    paste() {}
    onData() { return { dispose() {} } }
    getSelection() { return '' }
    reset() {}
    dispose() {}
  },
}))
// The fit addon sizes nothing in a page with no layout.
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { fit = () => undefined } }))
vi.mock('@xterm/xterm/css/xterm.css', () => ({}))
vi.mock('@/api/agentTerminal', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/api/agentTerminal')>(),
  streamAgentTerminal: mocks.streamAgentTerminal,
  sendAgentTerminalInput: vi.fn(async () => ({ written: 1 })),
  resizeAgentTerminal: vi.fn(async () => ({})),
  restartAgentTerminal: vi.fn(async () => ({ restarted: true })),
  setAgentTerminalDocument: vi.fn(async () => ({ path: '' })),
}))
vi.mock('@/features/history/public', async (importOriginal) => ({
  ...await importOriginal<typeof import('@/features/history/public')>(),
  documentCheckpoints: vi.fn(async () => []),
  currentDocumentVersion: vi.fn(async () => null),
}))

import { useWorkspaceAgent } from '@/features/agent/public'
import { installKitCatalog } from '@/lib/kitCatalog'
import { WorkspaceAgentPane } from './WorkspaceAgentPane'

// The pane loads its sidebar and its terminal lazily, and the terminal its card; loaded once here, they render when
// asked for.
await import('./WorkspaceAgentSidebar')
await import('@/features/agent/components/AgentTerminalPanel')
await import('@/features/agent/components/AgentTurnChanges')

class NoResize {
  observe() {}
  disconnect() {}
}

const flush = async () => {
  for (let tick = 0; tick < 5; tick += 1) await new Promise((resolve) => setTimeout(resolve, 0))
}

const session = { id: 7, user_id: 1, title: 'Claude Code', agent: 'claude', created_at: 1, updated_at: 1 }

// The events the runtime logs for a kit write a terminal agent made, as `terminals.rs` writes them: a turn opened at
// the first write, the call when it starts and its result, with the kit's receipt, when it ends.
const logged = [
  { seq: 0, at: 1_000, type: 'turn/start', turn: 1 },
  { seq: 1, at: 1_000, type: 'step/start', turn: 1, step: 1 },
  {
    seq: 2, at: 1_000, type: 'tool/call', turn: 1, step: 1, callId: 'kit-1', name: 'ink_run', hosted: false,
    arguments: { path: 'Notes.kink', steps: [{ command: 'text.append', params: { text: ' world' } }] },
  },
  {
    seq: 3, at: 2_000, type: 'tool/result', turn: 1, step: 1, callId: 'kit-1', name: 'ink_run', isError: false, hosted: false,
    content: [{ type: 'text', text: 'Ran 1 commands on `Notes.kink` (saved)' }],
    value: {
      name: 'ink_run',
      summary: 'Ran 1 commands on `Notes.kink` (saved)',
      output: {
        completed: [{ command: 'text.append' }], saved: true,
        document: { path: 'Notes.kink', summary: '11 characters', dirty: false },
        changes: { created: [], changed: [{ id: 'note-1', type: 'Note', fields: ['text'] }], moved: [], deleted: [] },
      },
    },
  },
]

describe('WorkspaceAgentPane with a terminal session', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    (globalThis as any).ResizeObserver = NoResize
    window.localStorage.clear()
    mocks.streamAgentTerminal.mockReset()
    mocks.listAgentSessionEvents.mockReset()
    installKitCatalog([{
      id: 'kit.ink', name: 'Ink', engine: { module: 'ink_engine', class: 'InkFile' },
      formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }], agent: { prefix: 'ink' },
    }] as any)
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  })

  afterEach(() => {
    act(() => root.unmount())
    container.remove()
  })

  it('reads the log again when the agent exits and shows the kit writes logged meanwhile', async () => {
    let exit: () => void = () => {}
    mocks.streamAgentTerminal.mockImplementation(({ onLine }: any) => new Promise<void>((resolve) => {
      exit = () => { onLine({ exited: 0 }); resolve() }
    }))
    // The log is empty when the session opens; the agent's writes are logged while it runs.
    let written = false
    mocks.listAgentSessionEvents.mockImplementation(async (_id: number, after = -1) => ({
      items: written ? logged.filter((event) => event.seq > after) : [],
    }))
    const onReviewModifiedArtifact = vi.fn()
    const latest: { current: ReturnType<typeof useWorkspaceAgent> | null } = { current: null }
    const settings = { providers: {}, models: { activeProvider: '', selectedModelByProvider: {} } } as any
    // The screen's error and feedback setters keep one identity across renders.
    const onError = vi.fn()
    const onFeedback = vi.fn()
    function Workspace() {
      const agent = useWorkspaceAgent({ settings, rootPath: '/test/workspace', onError, onFeedback } as any)
      latest.current = agent
      return createElement(WorkspaceAgentPane, {
        rootPath: '/test/workspace',
        agent,
        session: session as any,
        activeWorkspaceTab: undefined,
        activeWorkspaceDocumentPath: '',
        kitionAccount: { state: { status: 'signed-out', session: null } } as any,
        kitionAccountLinks: {} as any,
        onAddLocalSource: vi.fn(),
        onSend: vi.fn(),
        onOpenDocument: vi.fn(),
        onReviewModifiedArtifact,
        onImportFiles: vi.fn().mockResolvedValue([]),
      })
    }
    await act(async () => {
      root.render(createElement(Workspace))
      await flush()
    })
    await act(async () => {
      await latest.current!.openAgentSession(session as any)
      await flush()
    })
    expect(container.querySelector('[data-testid="agent-terminal-restart"]')).toBeNull()
    expect(latest.current!.agentSessionViews[7].turns).toEqual([])
    expect(container.querySelector('[data-testid="agent-turn-changes"]')).toBeNull()

    written = true
    expect(mocks.streamAgentTerminal).toHaveBeenCalledTimes(1)
    await act(async () => { exit(); await flush() })

    const card = container.querySelector('[data-testid="agent-turn-changes"]')
    expect(card?.getAttribute('aria-label')).toBe('What Claude Code changed in this session')
    expect(card?.textContent).toContain('Notes.kink')
    expect(card?.textContent).toContain('text.append')
    await act(async () => card!.querySelector<HTMLButtonElement>('[data-testid="agent-turn-change-locate"]')!.click())
    expect(onReviewModifiedArtifact).toHaveBeenCalledWith('Notes.kink')
  })
})
