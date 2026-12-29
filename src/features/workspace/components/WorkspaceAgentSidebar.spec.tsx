import { act, createElement, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import '@/i18n'
import { WorkspaceAgentSidebar } from './WorkspaceAgentSidebar'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
})

async function show(props: Partial<ComponentProps<typeof WorkspaceAgentSidebar>>) {
  await act(async () => root.render(createElement(WorkspaceAgentSidebar, { panelProps: null, ...props })))
  return Array.from(container.querySelectorAll('button'))
}

describe('the AI Chat panel without a chat', () => {
  it('only waits while a chat is being made', async () => {
    expect(await show({ emptyState: 'starting', onNewChat: vi.fn() })).toHaveLength(0)
    expect(container.querySelector('[role="status"]')?.textContent).toBe('Starting a chat…')
  })

  it('says a chat could not be made and tries again', async () => {
    const onNewChat = vi.fn()
    const [retry] = await show({ emptyState: 'failed', onNewChat })
    expect(container.querySelector('[role="alert"]')?.textContent).toContain('Could not start a chat.')
    expect(retry.textContent).toBe('Try again')
    await act(async () => retry.click())
    expect(onNewChat).toHaveBeenCalledOnce()
  })

  it('offers a new chat, and the history when there is one', async () => {
    const onNewChat = vi.fn()
    const onOpenHistory = vi.fn()
    expect((await show({ onNewChat })).map((button) => button.textContent)).toEqual(['New chat'])
    const [newChat, history] = await show({ onNewChat, onOpenHistory })
    await act(async () => newChat.click())
    await act(async () => history.click())
    expect(onNewChat).toHaveBeenCalledOnce()
    expect(history.textContent).toBe('View history')
    expect(onOpenHistory).toHaveBeenCalledOnce()
  })
})
