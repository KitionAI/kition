/**
 * The terminal view beside the chat view: framed as the chat, its colors following a switch between light and dark
 * while it runs, and the changes card once the session ends. The pane's wiring, from an empty log to the card built
 * from the kit writes the runtime logged, is in `WorkspaceAgentPane.terminal.spec.tsx`.
 */
import { act, createElement, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentDocumentChanges } from '../lib/agentTurnChanges'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  terminals: [] as Array<{ created: Record<string, any>; options: Record<string, any> }>,
  streamAgentTerminal: vi.fn(),
}))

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
