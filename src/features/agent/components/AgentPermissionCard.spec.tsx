import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { AgentPermissionCard } from './AgentPermissionCard'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

describe('AgentPermissionCard', () => {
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

  it('offers the agent\'s own answers, allow once first-class, and sends the chosen one', async () => {
    const onAnswer = vi.fn()
    const approval = {
      id: 'approval:t1',
      callId: 't1',
      toolName: 'agent_execute',
      reason: 'rm -rf build',
      options: [
        { id: 'always', name: 'Always allow', kind: 'allow_always' as const },
        { id: 'once', name: 'Allow once', kind: 'allow_once' as const },
        { id: 'no', name: 'Reject', kind: 'reject_once' as const },
      ],
    }
    await act(async () => root.render(createElement(AgentPermissionCard, { approval, agentName: 'Grok', onAnswer })))
    const card = container.querySelector('[data-testid="agent-permission"]')!
    expect(card.textContent).toContain('Grok asks for permission')
    expect(card.querySelector('code')!.textContent).toBe('rm -rf build')
    const buttons = Array.from(card.querySelectorAll('button'))
    expect(buttons.map((button) => button.textContent)).toEqual(['Always allow', 'Allow once', 'Reject'])
    expect(card.querySelector('.agent-shell-approval__allow')!.textContent).toBe('Allow once')
    await act(async () => buttons[2].click())
    expect(onAnswer).toHaveBeenCalledWith('t1', 'no')
  })
})
