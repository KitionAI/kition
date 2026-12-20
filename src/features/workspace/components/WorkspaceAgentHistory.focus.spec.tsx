/**
 * The history of chats keeps the keyboard while it is open: Tab and Shift+Tab go round its own
 * controls, and closing it gives the focus back to the History button.
 */
import { act, createElement, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession } from '@/api/agent'
import { WorkspaceAgentHistory, type AgentChatHistoryModel } from './WorkspaceAgentHistory'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
// cmdk keeps the selected row in view; jsdom has no layout.
Element.prototype.scrollIntoView = vi.fn()

const now = new Date().toISOString()
const sessions: AgentSession[] = [
  { id: 1, user_id: 1, title: 'Quarterly budget', agent: 'kition', created_at: now, updated_at: now },
  { id: 2, user_id: 1, title: 'Trip plan', agent: 'claude', created_at: now, updated_at: now },
]
const chats: AgentChatHistoryModel = {
  titleOf: (session) => session.title,
  isPinned: () => false,
  contentOf: () => '',
  rename: vi.fn(),
  togglePin: vi.fn(),
  remove: vi.fn(),
  loadContent: vi.fn(),
}

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
})

function History() {
  const [open, setOpen] = useState(false)
  return createElement(WorkspaceAgentHistory, {
    open,
    onOpenChange: setOpen,
    anchor: createElement('button', { type: 'button', 'data-testid': 'history-button', onClick: () => setOpen((was) => !was) }, 'History'),
    sessions,
    activeSessionId: 1,
    chats,
    onSelectSession: vi.fn(),
  })
}

const popover = () => document.querySelector<HTMLElement>('[data-testid="agent-history"]')
const button = () => container.querySelector<HTMLButtonElement>('[data-testid="history-button"]')!

function key(key: string, options: KeyboardEventInit = {}) {
  act(() => {
    (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...options }))
  })
}

function tabbables() {
  return Array.from(popover()!.querySelectorAll<HTMLElement>('input, button:not([disabled]), [tabindex]:not([tabindex="-1"])'))
}

describe('WorkspaceAgentHistory focus', () => {
  it('keeps Tab and Shift+Tab inside the open history', () => {
    act(() => root!.render(createElement(History)))
    act(() => { button().focus(); button().click() })
    const search = popover()!.querySelector('input')!
    expect(document.activeElement).toBe(search)

    const controls = tabbables()
    expect(controls.length).toBeGreaterThan(1)
    key('Tab', { shiftKey: true })
    expect(document.activeElement).toBe(controls.at(-1))
    expect(popover()!.contains(document.activeElement)).toBe(true)
    key('Tab')
    expect(document.activeElement).toBe(search)
  })

  it('gives the focus back to the History button when it closes', () => {
    act(() => root!.render(createElement(History)))
    act(() => { button().focus(); button().click() })
    expect(popover()).not.toBeNull()
    key('Escape')
    expect(popover()).toBeNull()
    expect(document.activeElement).toBe(button())
  })
})
