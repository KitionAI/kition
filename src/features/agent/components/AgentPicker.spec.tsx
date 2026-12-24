import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentStatus } from '@/api/agent'
import { AgentPicker } from './AgentPicker'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

const agents: AgentStatus[] = [
  { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true },
  { id: 'codex', name: 'Codex', kind: 'app-server', installed: true, path: '/opt/homebrew/bin/codex' },
  { id: 'gemini', name: 'Gemini', kind: 'acp', installed: true, path: '/usr/local/bin/agy' },
  { id: 'grok', name: 'Grok', kind: 'acp', installed: false, install_url: 'https://docs.grok.com/build/cli/' },
]

describe('AgentPicker', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
  })

  afterEach(() => {
    act(() => root.unmount())
    container.remove()
  })

  async function render(value: AgentStatus['id'] = 'kition', list = agents) {
    const onChange = vi.fn()
    const onInstall = vi.fn()
    await act(async () => root.render(createElement(AgentPicker, { agents: list, value, onChange, onInstall })))
    return { onChange, onInstall }
  }

  const click = (testId: string) =>
    act(async () => document.querySelector<HTMLButtonElement>(`[data-testid="${testId}"]`)!.click())

  it('shows API selected and no agent menu for Kition Agent', async () => {
    await render()
    expect(document.querySelector('[data-testid="agent-mode-api"]')!.getAttribute('aria-checked')).toBe('true')
    expect(document.querySelector('[data-testid="agent-picker-menu"]')).toBeNull()
  })

  it('shows the Kition credits left with Kition Agent when they are known', async () => {
    await act(async () => root.render(createElement(AgentPicker, { agents, value: 'kition', onChange: vi.fn(), kitionCredits: 1240 })))
    const api = document.querySelector('[data-testid="agent-mode-api"]')!
    expect(api.querySelector('[data-testid="agent-mode-credits"] [aria-hidden="true"]')?.textContent).toBe('1,240')
    expect(api.textContent).toContain('Kition credits left: 1,240')
    await render()
    expect(document.querySelector('[data-testid="agent-mode-credits"]')).toBeNull()
  })

  it('goes to the last agent used on this computer, else the first installed one', async () => {
    const first = await render()
    await click('agent-mode-agent')
    expect(first.onChange).toHaveBeenCalledWith('codex')
    window.localStorage.setItem('kition.agent.lastLocal', 'gemini')
    const second = await render()
    await click('agent-mode-agent')
    expect(second.onChange).toHaveBeenCalledWith('gemini')
    window.localStorage.removeItem('kition.agent.lastLocal')
  })

  it('lists only the agents on this computer and sends a missing one to its install page', async () => {
    const { onChange, onInstall } = await render('codex')
    await click('agent-picker-menu')
    const options = Array.from(document.querySelectorAll('[role="option"]')).map((option) => option.textContent)
    expect(options).toHaveLength(3)
    expect(options.join()).not.toContain('Kition Agent')
    expect(options[2]).toContain('Install')
    await click('agent-picker-option-gemini')
    expect(onChange).toHaveBeenCalledWith('gemini')
    await click('agent-picker-menu')
    await click('agent-picker-option-grok')
    expect(onInstall).toHaveBeenCalledWith(agents[3])
    expect(onChange).toHaveBeenCalledTimes(1)
  })

  it('names the chosen agent beside its logo, and every agent in the menu', async () => {
    await render('codex')
    const trigger = document.querySelector('[data-testid="agent-picker-menu"]')!
    expect(trigger.querySelector('.agent-monogram[data-agent="codex"] svg')).not.toBeNull()
    expect(trigger.textContent).toBe('Codex')
    await click('agent-picker-menu')
    expect(document.querySelector('[data-testid="agent-picker-option-gemini"] .agent-picker__name')?.textContent).toBe('Gemini')
    expect(document.querySelector('[data-testid="agent-picker-option-gemini"] .agent-monogram[data-agent="gemini"] svg')).not.toBeNull()
  })

  it('returns to Kition Agent from API', async () => {
    const { onChange } = await render('gemini')
    await click('agent-mode-api')
    expect(onChange).toHaveBeenCalledWith('kition')
  })

  it('offers the install list when no agent is installed', async () => {
    const { onChange } = await render('kition', agents.map((agent) => agent.kind === 'builtin' ? agent : { ...agent, installed: false }))
    await click('agent-mode-agent')
    expect(onChange).not.toHaveBeenCalled()
    expect(document.body.textContent).toContain('On this computer')
  })

  it('shows only the agent of a conversation in use, and nothing for Kition Agent', async () => {
    await act(async () => root.render(createElement(AgentPicker, { agents, value: 'codex', locked: true, onChange: vi.fn() })))
    expect(document.querySelector('[data-testid="agent-picker-locked"]')!.textContent).toContain('Codex')
    expect(document.querySelector('[data-testid="agent-mode-api"]')).toBeNull()
    await act(async () => root.render(createElement(AgentPicker, { agents, value: 'kition', locked: true, onChange: vi.fn() })))
    expect(container.textContent).toBe('')
  })
})
