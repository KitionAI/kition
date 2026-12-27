import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AgentStatus } from '@/api/agent'

const accountMock = vi.hoisted(() => ({ current: {} as any }))

vi.mock('@/features/account/public', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/features/account/public')>()),
  useKitionAccount: () => accountMock.current,
}))

import { AgentAiChoice } from './AgentAiChoice'

const agentLocales = import.meta.glob<{ aiChoice: { apiKey: { action: string } } }>(
  '/src/i18n/locales/*/agent.json',
  { eager: true, import: 'default' },
)
const settingsLocales = import.meta.glob<{ models: { paneTitle: string } }>(
  '/src/i18n/locales/*/settings.json',
  { eager: true, import: 'default' },
)

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root | null = null

const callbacks = {
  onAccountReady: vi.fn(),
  onApiKey: vi.fn(),
  onUseAgent: vi.fn(),
  onInstallAgent: vi.fn(),
  onNotNow: vi.fn(),
  onOpenAiSettings: vi.fn(),
}

const AGENTS = [
  { id: 'codex', name: 'Codex', kind: 'acp', installed: true },
  { id: 'gemini', name: 'Gemini', kind: 'acp', installed: false, install_url: 'https://example.com/install-gemini' },
] as AgentStatus[]

async function mount(agents: AgentStatus[] = AGENTS) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(AgentAiChoice, {
      workspaceName: 'Commercial Workspace',
      agents,
      ...callbacks,
    }))
    await Promise.resolve()
  })
}

async function click(selector: string) {
  await act(async () => {
    const button = container.querySelector(selector) as HTMLButtonElement
    button.click()
    await Promise.resolve()
    await Promise.resolve()
  })
}

function buttonNamed(name: string) {
  return Array.from(container.querySelectorAll('button')).find((button) => (button.getAttribute('aria-label') || button.textContent) === name) as HTMLButtonElement
}

beforeEach(() => {
  Object.values(callbacks).forEach((callback) => callback.mockReset())
  accountMock.current = {
    state: { status: 'signed_out', session: null, errorMessage: '' },
    ensureReady: vi.fn().mockResolvedValue(null),
    cancelConnect: vi.fn(),
  }
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
})

describe('AgentAiChoice', () => {
  it('shows every way to use AI in one inline block, never a dialog', async () => {
    await mount()

    expect(container.querySelector('[data-testid="agent-ai-choice"]')).not.toBeNull()
    expect(container.querySelector('[role="dialog"]')).toBeNull()
    expect(container.querySelector('h3')?.textContent).toBe('Choose how to use AI')
    expect(container.textContent).toContain('Commercial Workspace')
    expect(container.textContent).toContain('Kition account')
    expect(container.textContent).toContain('Use Kition Cloud models, paid for with credits.')
    // An account comes with no credits of its own, so nothing here may promise some.
    expect(container.textContent).not.toMatch(/free credits/i)
    expect(container.textContent).toContain('Your own API key')
    expect(container.textContent).toContain('You can change this any time in Settings › AI.')
    // Each agent of this computer, installed or not.
    expect(container.querySelector('[data-testid="agent-ai-choice-agent-codex"]')?.textContent).toContain('Installed')
    expect(container.querySelector('[data-testid="agent-ai-choice-agent-gemini"]')?.textContent).toContain('Not installed')
    expect(container.querySelector('[data-testid="agent-ai-choice-not-now"]')?.textContent).toBe('Not now')
    // Every action is a button, so the keyboard reaches each one.
    for (const action of container.querySelectorAll('[data-testid^="agent-ai-choice-"]:not(li)')) {
      expect(action.tagName).toBe('BUTTON')
    }
  })

  it('routes your own API key directly to Models & providers', async () => {
    await mount()
    expect(container.querySelector('[data-testid="agent-ai-choice-api-key"]')?.textContent).toContain('Open Models & providers')
    await click('[data-testid="agent-ai-choice-api-key"]')

    expect(callbacks.onApiKey).toHaveBeenCalledTimes(1)
    expect(callbacks.onNotNow).not.toHaveBeenCalled()
  })

  it('uses an installed agent and opens the install page of one that is not installed', async () => {
    await mount()
    await act(async () => buttonNamed('Use Codex').click())
    expect(callbacks.onUseAgent).toHaveBeenCalledTimes(1)
    expect(callbacks.onUseAgent.mock.calls[0][0]).toMatchObject({ id: 'codex' })

    await act(async () => buttonNamed('Install Gemini').click())
    expect(callbacks.onInstallAgent).toHaveBeenCalledTimes(1)
    expect(callbacks.onInstallAgent.mock.calls[0][0]).toMatchObject({ id: 'gemini' })
    expect(buttonNamed('Use Gemini')).toBeUndefined()
  })

  it('lists no agent row when this computer has none to offer', async () => {
    await mount([])
    expect(container.querySelector('[data-testid^="agent-ai-choice-agent-"]')).toBeNull()
    expect(container.querySelector('[data-testid="agent-ai-choice-account"]')).not.toBeNull()
  })

  it('chooses the Kition account only after a usable account is ready', async () => {
    accountMock.current.ensureReady.mockResolvedValue({
      access_token: 'token',
      token_prefix: 'prefix',
      user_id: 7,
      user_email: 'member@kition.ai',
      expires_at: 1_785_542_400_000,
      credit_total: 100,
      credit_balance: 80,
    })
    await mount()
    await click('[data-testid="agent-ai-choice-account"]')

    expect(accountMock.current.ensureReady).toHaveBeenCalledTimes(1)
    expect(callbacks.onAccountReady).toHaveBeenCalledTimes(1)
  })

  it('says why when the account cannot be used, and chooses nothing', async () => {
    await mount()
    await click('[data-testid="agent-ai-choice-account"]')

    expect(accountMock.current.ensureReady).toHaveBeenCalledTimes(1)
    expect(callbacks.onAccountReady).not.toHaveBeenCalled()
    expect(container.querySelector('[role="alert"]')?.textContent).toContain('Kition account')
  })

  it('keeps cancellation available while browser sign-in is pending', async () => {
    accountMock.current.state.status = 'connecting'
    await mount()

    const button = container.querySelector('[data-testid="agent-ai-choice-account"]') as HTMLButtonElement
    expect(button.disabled).toBe(false)
    expect(button.textContent).toContain('Cancel sign-in')
    await click('[data-testid="agent-ai-choice-account"]')

    expect(accountMock.current.cancelConnect).toHaveBeenCalledTimes(1)
  })

  it('has one primary button, the account, and says what to do while the browser is open', async () => {
    await mount()
    const primary = Array.from(container.querySelectorAll('[data-variant="primary"]')).map((button) => button.getAttribute('data-testid'))
    expect(primary).toEqual(['agent-ai-choice-account'])

    await act(async () => root?.unmount())
    container.remove()
    accountMock.current.state.status = 'connecting'
    await mount()
    expect(container.querySelector('[data-variant="primary"]')).toBeNull()
    expect(container.querySelector('[aria-live="polite"]')?.textContent).toBe('Finish signing in in your browser.')
  })

  it('offers one install for two agents of one install page, and none for what is installed', async () => {
    const page = 'https://example.com/install-codex'
    const codex = { id: 'codex', name: 'Codex', kind: 'app-server', installed: false, install_url: page }
    const terminal = { id: 'codex-terminal', name: 'Codex (terminal)', kind: 'terminal', installed: false, install_url: page }
    await mount([codex, terminal] as AgentStatus[])
    expect(buttonNamed('Install Codex')).toBeDefined()
    expect(buttonNamed('Install Codex (terminal)')).toBeUndefined()
    expect(container.textContent).toContain('Install one to use it here')
  })

  it('can be put off with Not now without choosing a provider', async () => {
    await mount()
    await click('[data-testid="agent-ai-choice-not-now"]')

    expect(callbacks.onNotNow).toHaveBeenCalledTimes(1)
    expect(callbacks.onApiKey).not.toHaveBeenCalled()
    expect(callbacks.onAccountReady).not.toHaveBeenCalled()
    expect(accountMock.current.ensureReady).not.toHaveBeenCalled()
  })

  it('links to Settings › AI', async () => {
    await mount()
    await click('[data-testid="agent-ai-choice-settings"]')

    expect(callbacks.onOpenAiSettings).toHaveBeenCalledTimes(1)
  })

  it('names the AI providers pane by its own title in every locale', () => {
    const locales = Object.keys(agentLocales)
    expect(locales.length).toBeGreaterThan(1)
    for (const path of locales) {
      const settingsPath = path.replace('agent.json', 'settings.json')
      const paneTitle = settingsLocales[settingsPath]?.models.paneTitle
      expect(paneTitle, settingsPath).toBeTruthy()
      expect(agentLocales[path].aiChoice.apiKey.action, path).toContain(paneTitle)
    }
  })
})
