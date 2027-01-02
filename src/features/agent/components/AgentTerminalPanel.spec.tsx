import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  written: [] as Uint8Array[],
  pasted: [] as string[],
  onData: null as null | ((data: string) => void),
  streamAgentTerminal: vi.fn(),
  sendAgentTerminalInput: vi.fn(),
  resizeAgentTerminal: vi.fn(),
  restartAgentTerminal: vi.fn(),
  setAgentTerminalDocument: vi.fn(),
}))

vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    cols = 80
    rows = 24
    loadAddon() {}
    open() {}
    write(data: Uint8Array) { mocks.written.push(data) }
    paste(text: string) { mocks.pasted.push(text) }
    onData(handler: (data: string) => void) {
      mocks.onData = handler
      return { dispose() {} }
    }
    getSelection() { return '' }
    reset() {}
    dispose() {}
  },
}))
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { fit() {} } }))
vi.mock('@xterm/xterm/css/xterm.css', () => ({}))
vi.mock('@/api/agentTerminal', async (original) => ({
  ...(await original<typeof import('@/api/agentTerminal')>()),
  streamAgentTerminal: mocks.streamAgentTerminal,
  sendAgentTerminalInput: mocks.sendAgentTerminalInput,
  resizeAgentTerminal: mocks.resizeAgentTerminal,
  restartAgentTerminal: mocks.restartAgentTerminal,
  setAgentTerminalDocument: mocks.setAgentTerminalDocument,
}))

class NoResize {
  observe() {}
  disconnect() {}
}

describe('AgentTerminalPanel', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    (globalThis as any).ResizeObserver = NoResize
    mocks.written.length = 0
    mocks.pasted.length = 0
    for (const mock of [mocks.streamAgentTerminal, mocks.sendAgentTerminalInput, mocks.resizeAgentTerminal, mocks.restartAgentTerminal, mocks.setAgentTerminalDocument]) mock.mockReset()
    mocks.setAgentTerminalDocument.mockResolvedValue({ path: '' })
    mocks.sendAgentTerminalInput.mockResolvedValue({ written: 1 })
    mocks.restartAgentTerminal.mockResolvedValue({ restarted: true })
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  })

  afterEach(() => {
    act(() => root.unmount())
    container.remove()
  })

  async function render() {
    const { AgentTerminalPanel } = await import('./AgentTerminalPanel')
    await act(async () => root.render(createElement(AgentTerminalPanel, {
      sessionId: 7,
      agentId: 'claude',
      agentName: 'Claude Code',
      currentDocumentPath: 'Decks/Launch.kslide',
    })))
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)) })
  }

  it('shows the output, passes keys through, pastes the document path and offers a restart after exit', async () => {
    mocks.streamAgentTerminal.mockImplementation(async ({ onLine }: any) => {
      onLine({ seq: 1, data: 'aGk=' })
      onLine({ exited: 0 })
    })
    await render()
    expect(mocks.streamAgentTerminal).toHaveBeenCalledWith(expect.objectContaining({ sessionId: 7, after: 0, size: { cols: 80, rows: 24 } }))
    expect(new TextDecoder().decode(mocks.written[0])).toBe('hi')
    expect(container.querySelector('[data-testid="agent-terminal-status"]')!.textContent).toBe('Exited')

    await act(async () => mocks.onData?.('ls\r'))
    expect(mocks.sendAgentTerminalInput).toHaveBeenCalledWith(7, 'ls\r')

    const pasteButton = Array.from(container.querySelectorAll('button')).find((button) => button.textContent?.includes('Document path'))!
    expect(pasteButton.disabled).toBe(true)

    mocks.streamAgentTerminal.mockImplementation(() => new Promise(() => {}))
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-terminal-restart"]')!.click())
    expect(mocks.restartAgentTerminal).toHaveBeenCalledWith(7, { cols: 80, rows: 24 })
    expect(container.querySelector('[data-testid="agent-terminal-restart"]')).toBeNull()
    await act(async () => pasteButton.click())
    expect(mocks.pasted).toEqual(['Decks/Launch.kslide'])
  })

  it('says that the chat\'s conversation is not on this computer, until the agent is started again', async () => {
    mocks.streamAgentTerminal.mockImplementation(async ({ onLine }: any) => {
      onLine({ conversation: 'missing' })
      onLine({ seq: 1, data: 'aGk=' })
      onLine({ exited: 0 })
    })
    await render()
    const notice = () => container.querySelector('[data-testid="agent-terminal-conversation-missing"]')
    expect(notice()!.textContent).toBe('Claude Code has no record of this chat\'s conversation on this computer, so a new one begins here.')
    expect(mocks.written).toHaveLength(1)

    mocks.streamAgentTerminal.mockImplementation(() => new Promise(() => {}))
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="agent-terminal-restart"]')!.click())
    expect(notice()).toBeNull()
  })

  it('tells the runtime which document is open beside the terminal', async () => {
    mocks.streamAgentTerminal.mockImplementation(() => new Promise(() => {}))
    await render()
    expect(mocks.setAgentTerminalDocument).toHaveBeenCalledWith(7, 'Decks/Launch.kslide')
  })

  it('counts typing, not the terminal\'s own replies, as use', async () => {
    mocks.streamAgentTerminal.mockImplementation(() => new Promise(() => {}))
    const onUsed = vi.fn()
    const { AgentTerminalPanel } = await import('./AgentTerminalPanel')
    await act(async () => root.render(createElement(AgentTerminalPanel, { sessionId: 7, agentId: 'claude', agentName: 'Claude Code', onUsed })))
    await act(async () => mocks.onData?.('\u001b[I'))
    expect(onUsed).not.toHaveBeenCalled()
    await act(async () => mocks.onData?.('y'))
    expect(onUsed).toHaveBeenCalledTimes(1)
  })
})
