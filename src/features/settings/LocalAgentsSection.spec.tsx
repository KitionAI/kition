import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  listAgents: vi.fn(),
  checkAgent: vi.fn(),
  openExternalURL: vi.fn(),
}))

vi.mock('@/api/agent', () => ({ listAgents: mocks.listAgents, checkAgent: mocks.checkAgent }))
vi.mock('@/services/desktop', async (original) => ({
  ...(await original<typeof import('@/services/desktop')>()),
  openExternalURL: mocks.openExternalURL,
}))

describe('LocalAgentsSection', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    window.localStorage.clear()
    for (const mock of Object.values(mocks)) mock.mockReset()
    mocks.listAgents.mockResolvedValue({
      items: [
        { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true },
        { id: 'codex', name: 'Codex', kind: 'app-server', installed: true, path: '/opt/homebrew/bin/codex', sign_in: 'codex login' },
        { id: 'claude', name: 'Claude Code', kind: 'terminal', installed: true, path: '/usr/local/bin/claude', sign_in: 'claude' },
        { id: 'grok', name: 'Grok', kind: 'acp', installed: false, install_url: 'https://docs.grok.com/build/cli/' },
      ],
    })
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  })

  afterEach(() => {
    act(() => root.unmount())
    container.remove()
  })

  async function render() {
    const { LocalAgentsSection } = await import('./LocalAgentsSection')
    await act(async () => root.render(createElement(LocalAgentsSection)))
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)) })
  }

  it('chooses the default agent among the installed ones', async () => {
    await render()
    const select = container.querySelector<HTMLSelectElement>('[data-testid="settings-default-agent"]')!
    expect(Array.from(select.options).map((option) => option.value)).toEqual(['kition', 'codex', 'claude'])
    await act(async () => {
      select.value = 'codex'
      select.dispatchEvent(new Event('change', { bubbles: true }))
    })
    const { loadDesktopSettings } = await import('@/services/desktopSettings')
    await vi.waitFor(async () => expect((await loadDesktopSettings()).agents.defaultAgent).toBe('codex'))
  })

  it('checks an agent and shows what it found, or why it failed', async () => {
    mocks.checkAgent.mockResolvedValueOnce({ ok: true, model: 'gpt-6.3-astra', elapsed_ms: 4500 })
    mocks.checkAgent.mockResolvedValueOnce({ ok: false, message: 'Sign in to Codex first: run `codex login`.', elapsed_ms: 300 })
    await render()
    const check = () => container.querySelector<HTMLButtonElement>('[data-testid="settings-agent-check-codex"]')!
    await act(async () => check().click())
    expect(mocks.checkAgent).toHaveBeenCalledWith('codex')
    expect(container.querySelector('[data-testid="settings-agent-result-codex"]')!.textContent).toBe('Ready · gpt-6.3-astra · 4.5 s')
    await act(async () => check().click())
    expect(container.querySelector('[data-testid="settings-agent-result-codex"]')!.textContent).toContain('codex login')
  })

  it('shows each local agent with its logo', async () => {
    await render()
    for (const id of ['codex', 'claude', 'grok']) {
      const logo = container.querySelector(`.settings-row-copy [data-agent="${id}"]`)
      expect(logo?.querySelector('svg, img'), id).toBeTruthy()
    }
  })

  it('sends a missing agent to its install page', async () => {
    await render()
    const grok = container.querySelector('[data-testid="settings-agent-grok"]')!
    expect(grok.querySelector('[data-testid="settings-agent-check-grok"]')).toBeNull()
    await act(async () => grok.querySelector<HTMLButtonElement>('button')!.click())
    expect(mocks.openExternalURL).toHaveBeenCalledWith('https://docs.grok.com/build/cli/')
  })
})
