/**
 * The history of chats keeps the keyboard while it is open: Tab and Shift+Tab go round its own
 * controls, closing it gives the focus back to the History button (also when a press opened it and
 * left the focus elsewhere, as WebKit does), and a Pin or Delete that moves or removes the focused
 * row leaves the focus on that chat's button or in the search field.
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

  it('gives the focus back to the History button a press opened it with, though the press left the focus elsewhere', () => {
    act(() => root!.render(createElement(History)))
    const composer = document.createElement('textarea')
    container.appendChild(composer)
    composer.focus()
    // WebKit: a pressed button takes no focus, so the message box keeps it while the press opens the history.
    act(() => {
      button().dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0 }))
      button().click()
    })
    expect(popover()).not.toBeNull()
    expect(document.activeElement).toBe(popover()!.querySelector('input'))
    key('Escape')
    expect(popover()).toBeNull()
    expect(document.activeElement).toBe(button())
  })

  it('keeps the focus on a chat whose Pin moved its row, and in the search field when Delete took the row out', () => {
    act(() => root!.render(createElement(LiveHistory)))
    act(() => { button().focus(); button().click() })
    const row = (id: number) => popover()!.querySelector<HTMLElement>(`[data-session-id="${id}"]`)

    const pin = row(2)!.querySelector<HTMLButtonElement>('[data-testid="agent-history-pin"]')!
    act(() => { pin.focus(); pin.click() })
    // The row moved into Pinned and was drawn again; the focus is on its Pin (now Unpin).
    const pinnedAgain = row(2)!.querySelector<HTMLButtonElement>('[data-testid="agent-history-pin"]')!
    expect(pinnedAgain).not.toBe(pin)
    expect(document.activeElement).toBe(pinnedAgain)
    expect(pinnedAgain.getAttribute('aria-label')).toBe('Unpin')

    const remove = row(2)!.querySelector<HTMLButtonElement>('[data-testid="agent-history-delete"]')!
    act(() => { remove.focus(); remove.click() })
    expect(row(2)).toBeNull()
    expect(document.activeElement).toBe(popover()!.querySelector('input'))
    expect(popover()!.contains(document.activeElement)).toBe(true)
  })
})

/** A history whose Pin and Delete change what it shows, as useAgentChatIndex does. */
function LiveHistory() {
  const [open, setOpen] = useState(false)
  const [shown, setShown] = useState(sessions)
  const [pinned, setPinned] = useState<Set<number>>(() => new Set())
  return createElement(WorkspaceAgentHistory, {
    open,
    onOpenChange: setOpen,
    anchor: createElement('button', { type: 'button', 'data-testid': 'history-button', onClick: () => setOpen((was) => !was) }, 'History'),
    sessions: shown,
    activeSessionId: 1,
    chats: {
      ...chats,
      isPinned: (id: number) => pinned.has(id),
      togglePin: (id: number) => setPinned((current) => {
        const next = new Set(current)
        if (next.has(id)) next.delete(id)
        else next.add(id)
        return next
      }),
      remove: (session: AgentSession) => setShown((current) => current.filter((each) => each.id !== session.id)),
    },
    onSelectSession: vi.fn(),
  })
}
