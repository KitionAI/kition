/**
 * The terminal view beside the chat view: framed as the chat, its colors following a switch between light and dark
 * while it runs, and the changes card once the session ends, built from the kit writes the runtime logged for the
 * session (`crates/kition-agent/src/terminals.rs`).
 */
import { act, createElement, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentDocumentChanges } from '../lib/agentTurnChanges'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  terminals: [] as Array<{ created: Record<string, any>; options: Record<string, any> }>,
  streamAgentTerminal: vi.fn(),
  listAgentSessionEvents: vi.fn(),
}))

vi.mock('@/api/agent', () => ({
  answerAgentApproval: vi.fn(),
  cancelAgentTurn: vi.fn(),
  listAgents: vi.fn(async () => ({ items: [] })),
  createAgentSession: vi.fn(),
  deleteAgentSession: vi.fn(),
  listAgentSessionEvents: mocks.listAgentSessionEvents,
  listAgentSessions: vi.fn(async () => ({ items: [] })),
  streamAgentMessage: vi.fn(),
}))
vi.mock('@/services/desktop', () => ({
  isDesktopRuntime: () => true,
  listWorkspaceDocuments: () => Promise.resolve({ items: [] }),
}))
vi.mock('@/services/desktopNotifications', () => ({ notifyFromAgentEvent: vi.fn() }))

vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    cols = 80
    rows = 24
    options: Record<string, any>
    constructor(created: Record<string, any>) {
      this.options = { ...created }
      mocks.terminals.push({ created, options: this.options })
    }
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
vi.mock('@/api/agentTerminal', async (original) => ({
  ...(await original<typeof import('@/api/agentTerminal')>()),
  streamAgentTerminal: mocks.streamAgentTerminal,
  sendAgentTerminalInput: vi.fn(async () => ({ written: 1 })),
  resizeAgentTerminal: vi.fn(async () => ({})),
  restartAgentTerminal: vi.fn(async () => ({ restarted: true })),
  setAgentTerminalDocument: vi.fn(async () => ({ path: '' })),
}))
vi.mock('@/features/kits/public', () => ({
  revealInKit: vi.fn(),
  whenKitDocumentMounted: vi.fn(async (path: string) => ({ path })),
  useAgentDraft: vi.fn(() => false),
  discardAgentDraft: vi.fn(async () => {}),
  reviewAgentDraft: vi.fn(),
}))
vi.mock('@/features/history/public', () => ({
  documentCheckpoints: vi.fn(async () => []),
  currentDocumentVersion: vi.fn(async () => null),
  restoreDocumentCheckpoint: vi.fn(async () => {}),
  requestDocumentHistory: vi.fn(),
}))

class NoResize {
  observe() {}
  disconnect() {}
}

const changes: AgentDocumentChanges[] = [{
  path: 'Docs/Report.kdoc', kit: 'doc', mode: 'live', commands: ['text.insert'], summaries: ['Added a summary'],
  objects: [], changeCount: 2, parts: [], ranges: [], created: false, rewritten: false, firstAt: 1, lastAt: 2,
}]

const root = document.documentElement
const flush = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('AgentTerminalPanel beside the chat', () => {
  let container: HTMLDivElement
  let reactRoot: Root

  beforeEach(() => {
    (globalThis as any).ResizeObserver = NoResize
    mocks.terminals.length = 0
    mocks.streamAgentTerminal.mockReset()
    container = document.createElement('div')
    document.body.appendChild(container)
    reactRoot = createRoot(container)
  })

  afterEach(() => {
    act(() => reactRoot.unmount())
    container.remove()
    root.classList.remove('dark')
    root.style.removeProperty('--card')
  })

  async function render(extra: Partial<ComponentProps<typeof import('./AgentTerminalPanel').AgentTerminalPanel>> = {}) {
    const { AgentTerminalPanel } = await import('./AgentTerminalPanel')
    await act(async () => reactRoot.render(createElement(AgentTerminalPanel, {
      sessionId: 7, agentId: 'claude', agentName: 'Claude Code', ...extra,
    })))
    await act(async () => { await flush() })
  }

  it('frames the terminal in a card with its tools under it, the agent named above it', async () => {
    mocks.streamAgentTerminal.mockImplementation(() => new Promise(() => {}))
    await render()
    expect(container.querySelector('.agent-terminal__bar')?.textContent).toContain('Claude Code')
    const frame = container.querySelector('.agent-terminal__frame')!
    expect(Array.from(frame.children).map((child) => child.className)).toEqual(['agent-terminal__screen', 'agent-terminal__tools'])
  })

  it('takes the new colors when the person switches to dark while it runs', async () => {
    mocks.streamAgentTerminal.mockImplementation(() => new Promise(() => {}))
    root.style.setProperty('--card', '0 0% 100%')
    await render()
    const [terminal] = mocks.terminals
    expect(terminal.created.theme.background).toBe('hsl(0 0% 100%)')
    await act(async () => {
      root.style.setProperty('--card', '240 6% 12%')
      root.classList.add('dark')
      await flush()
    })
    expect(terminal.options.theme.background).toBe('hsl(240 6% 12%)')
    expect(mocks.terminals).toHaveLength(1)
  })

  it('shows the changes card once the session ends, and reads the log again for it', async () => {
    let end: () => void = () => {}
    mocks.streamAgentTerminal.mockImplementation(({ onLine }: any) => new Promise<void>((resolve) => {
      end = () => { onLine({ exited: 0 }); resolve() }
    }))
    const onEnded = vi.fn()
    const onOpenDocument = vi.fn()
    await render({ changes, onOpenDocument, onEnded })
    expect(container.querySelector('[data-testid="agent-turn-changes"]')).toBeNull()
    expect(onEnded).not.toHaveBeenCalled()

    await act(async () => { end(); await flush() })
    // The card is loaded on first use.
    await act(async () => { await import('./AgentTurnChanges'); await flush() })
    const card = container.querySelector('[data-testid="agent-turn-changes"]')!
    expect(card.getAttribute('aria-label')).toBe('What Claude Code changed in this session')
    expect(card.textContent).toContain('Report.kdoc')
    expect(card.textContent).toContain('Added a summary')
    expect(onEnded).toHaveBeenCalledTimes(1)
    await act(async () => card.querySelector<HTMLButtonElement>('[data-testid="agent-turn-change-locate"]')!.click())
    expect(onOpenDocument).toHaveBeenCalledWith('Docs/Report.kdoc')
  })

  it('shows no card for a session that changed nothing', async () => {
    mocks.streamAgentTerminal.mockImplementation(async ({ onLine }: any) => { onLine({ exited: 0 }) })
    await render({ changes: [], onOpenDocument: vi.fn() })
    expect(container.querySelector('[data-testid="agent-terminal-restart"]')).not.toBeNull()
    expect(container.querySelector('[data-testid="agent-turn-changes"]')).toBeNull()
  })
})

describe('a terminal session from an empty log to its changes card', () => {
  let container: HTMLDivElement
  let reactRoot: Root

  beforeEach(() => {
    (globalThis as any).ResizeObserver = NoResize
    mocks.terminals.length = 0
    mocks.streamAgentTerminal.mockReset()
    mocks.listAgentSessionEvents.mockReset()
    container = document.createElement('div')
    document.body.appendChild(container)
    reactRoot = createRoot(container)
  })

  afterEach(() => {
    act(() => reactRoot.unmount())
    container.remove()
  })

  // The events the runtime logs for a kit write a terminal agent completed, as `terminals.rs` writes them: a turn
  // opened at the first write, the call and its result with the kit's receipt.
  const logged = [
    { seq: 0, at: 1_000, type: 'turn/start', turn: 1 },
    { seq: 1, at: 1_000, type: 'step/start', turn: 1, step: 1 },
    {
      seq: 2, at: 2_000, type: 'tool/call', turn: 1, step: 1, callId: 'kit-1', name: 'ink_run', hosted: false,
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

  it('reads the log again when the agent exits and shows the kit writes logged meanwhile', async () => {
    const { installKitCatalog } = await import('@/lib/kitCatalog')
    installKitCatalog([{
      id: 'kit.ink', name: 'Ink', engine: { module: 'ink_engine', class: 'InkFile' },
      formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }], agent: { prefix: 'ink' },
    }])
    let exit: () => void = () => {}
    mocks.streamAgentTerminal.mockImplementation(({ onLine }: any) => new Promise<void>((resolve) => {
      exit = () => { onLine({ exited: 0 }); resolve() }
    }))
    // The log is empty when the session opens; the agent's writes are logged while it runs.
    let written = false
    mocks.listAgentSessionEvents.mockImplementation(async (_id: number, after = -1) => ({
      items: written ? logged.filter((event) => event.seq > after) : [],
    }))
    const { useWorkspaceAgent } = await import('../hooks/useWorkspaceAgent')
    const { agentSessionChanges } = await import('../lib/agentTurnChanges')
    const { emptyAgentSessionView } = await import('../lib/agentSessionView')
    const { AgentTerminalPanel } = await import('./AgentTerminalPanel')
    const onOpenDocument = vi.fn()
    const latest: { current: any } = { current: null }
    const settings = { providers: {}, models: { activeProvider: '', selectedModelByProvider: {} } } as any
    // Wired as the workspace's agent pane wires a terminal session.
    function Pane() {
      const agent = useWorkspaceAgent({ settings, rootPath: '/test/workspace', onError: vi.fn(), onFeedback: vi.fn() } as any)
      latest.current = agent
      return createElement(AgentTerminalPanel, {
        sessionId: 7, agentId: 'claude', agentName: 'Claude Code',
        changes: agentSessionChanges((agent.agentSessionViews[7] ?? emptyAgentSessionView()).turns),
        onOpenDocument,
        onEnded: () => void agent.reloadAgentSessionEvents(7),
      })
    }
    await act(async () => reactRoot.render(createElement(Pane)))
    await act(async () => {
      await latest.current.openAgentSession({ id: 7, user_id: 1, title: 'Claude Code', agent: 'claude', created_at: 1, updated_at: 1 })
      await flush()
    })
    expect(latest.current.agentSessionViews[7].turns).toEqual([])
    expect(container.querySelector('[data-testid="agent-turn-changes"]')).toBeNull()

    written = true
    await act(async () => { exit(); await flush() })
    await act(async () => { await import('./AgentTurnChanges'); await flush(); await flush() })

    const card = container.querySelector('[data-testid="agent-turn-changes"]')
    expect(card?.getAttribute('aria-label')).toBe('What Claude Code changed in this session')
    expect(card?.textContent).toContain('Notes.kink')
    expect(card?.textContent).toContain('text.append')
    await act(async () => card!.querySelector<HTMLButtonElement>('[data-testid="agent-turn-change-locate"]')!.click())
    expect(onOpenDocument).toHaveBeenCalledWith('Notes.kink')
  })
})
