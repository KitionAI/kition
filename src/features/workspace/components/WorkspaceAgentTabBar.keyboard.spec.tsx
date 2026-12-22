/**
 * The chat tabs from the keyboard: Tab reaches only the active chat's tab, ← and → move to the chat before or after
 * (round the ends), Home and End to the first and last, and the chat moved to opens.
 */
import { act, createElement, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession } from '@/api/agent'
import { WorkspaceAgentTabBar } from './WorkspaceAgentTabBar'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true
Element.prototype.scrollIntoView = vi.fn()

const chats = {
  titleOf: (session: Pick<AgentSession, 'title'>) => session.title,
  isPinned: () => false,
  contentOf: () => '',
  rename: vi.fn(),
  togglePin: vi.fn(),
  remove: vi.fn(),
  loadContent: vi.fn(() => () => undefined),
}

const now = '2026-12-01T00:00:00Z'
const sessions: AgentSession[] = [1, 2, 3].map((id) => ({
  id, user_id: 1, title: ['Budget', 'Trip', 'Launch'][id - 1], agent: 'kition', created_at: now, updated_at: now,
}))

let container: HTMLDivElement
let portal: HTMLDivElement
let root: Root | null = null
const selected: number[] = []

beforeEach(() => {
  container = document.createElement('div')
  portal = document.createElement('div')
  document.body.append(container, portal)
  selected.length = 0
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
  portal.remove()
})

function TabBar({ initial }: { initial: number | null }) {
  const [active, setActive] = useState<number | null>(initial)
  return createElement(WorkspaceAgentTabBar, {
    portal,
    open: true,
    activeSessionId: active,
    sessions,
    openSessions: sessions,
    historyOpen: false,
    onToggleOpen: vi.fn(),
    onCreateSession: vi.fn(),
    onCloseSession: vi.fn(),
    onSelectSession: (session: AgentSession) => {
      selected.push(session.id)
      setActive(session.id)
    },
    onToggleHistory: vi.fn(),
    chats,
  })
}

const tabs = () => Array.from(portal.querySelectorAll<HTMLButtonElement>('[role="tab"]'))
const titleOfFocused = () => (document.activeElement as HTMLElement | null)?.textContent

function press(key: string) {
  act(() => {
    document.activeElement?.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }))
  })
}

describe('WorkspaceAgentTabBar from the keyboard', () => {
  it('leaves one tab in the Tab order: the active chat\'s, else the first', () => {
    act(() => {
      root = createRoot(container)
      root.render(createElement(TabBar, { initial: 2 }))
    })
    expect(tabs().map((tab) => tab.tabIndex)).toEqual([-1, 0, -1])

    act(() => root!.render(createElement(TabBar, { key: 'none', initial: null })))
    expect(tabs().map((tab) => tab.tabIndex)).toEqual([0, -1, -1])
  })

  it('moves between the chats with the arrow keys, Home and End, opening each', () => {
    act(() => {
      root = createRoot(container)
      root.render(createElement(TabBar, { initial: 1 }))
    })
    act(() => tabs()[0].focus())

    press('ArrowRight')
    expect(titleOfFocused()).toBe('Trip')
    expect(tabs()[1].getAttribute('aria-selected')).toBe('true')
    expect(tabs().map((tab) => tab.tabIndex)).toEqual([-1, 0, -1])

    press('End')
    expect(titleOfFocused()).toBe('Launch')
    press('ArrowRight')
    expect(titleOfFocused()).toBe('Budget')
    press('ArrowLeft')
    expect(titleOfFocused()).toBe('Launch')
    press('Home')
    expect(titleOfFocused()).toBe('Budget')
    expect(selected).toEqual([2, 3, 1, 3, 1])

    // Other keys are left to the tab.
    press('a')
    expect(selected).toHaveLength(5)
  })
})
