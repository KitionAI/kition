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

  async function open(onChange = vi.fn(), onInstall = vi.fn()) {
    await act(async () => root.render(createElement(AgentPicker, { agents, value: 'kition', onChange, onInstall })))
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="agent-picker"]')!.click())
    return { onChange, onInstall }
  }

  it('lists Kition Agent, then the agents on this computer', async () => {
    await open()
    const options = Array.from(document.querySelectorAll('[role="option"]')).map((option) => option.textContent)
    expect(options[0]).toContain('Kition Agent')
    expect(document.body.textContent).toContain('On this computer')
    expect(options[1]).toContain('Codex')
    expect(options[2]).toContain('Gemini')
    expect(options[3]).toContain('Install')
  })

  it('switches to an installed agent and sends a missing one to its install page', async () => {
    const { onChange, onInstall } = await open()
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="agent-picker-option-gemini"]')!.click())
    expect(onChange).toHaveBeenCalledWith('gemini')
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="agent-picker"]')!.click())
    await act(async () => document.querySelector<HTMLButtonElement>('[data-testid="agent-picker-option-grok"]')!.click())
    expect(onInstall).toHaveBeenCalledWith(agents[3])
    expect(onChange).toHaveBeenCalledTimes(1)
  })
})
