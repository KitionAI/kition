import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession } from '@/api/agent'
import { WorkspaceAgentTabBar } from './WorkspaceAgentTabBar'

let container: HTMLDivElement
let portal: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  container = document.createElement('div')
  portal = document.createElement('div')
  document.body.append(container, portal)
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  container.remove()
  portal.remove()
})

function renderTabBar(open: boolean, onToggleOpen = vi.fn(), showOpenButton?: boolean) {
  act(() => {
    root = createRoot(container)
    root.render(createElement(WorkspaceAgentTabBar, {
      portal,
      open,
      showOpenButton,
      activeSessionId: null,
      sessions: [],
      openSessions: [],
      historyOpen: false,
      onToggleOpen,
      onCreateSession: vi.fn(),
      onCloseSession: vi.fn(),
      onSelectSession: vi.fn(),
      onToggleHistory: vi.fn(),
    }))
  })
}

describe('WorkspaceAgentTabBar', () => {
  it('shows only Open AI Chat in the topbar while the pane is closed', () => {
    const onToggleOpen = vi.fn()
    renderTabBar(false, onToggleOpen)

    expect(portal.childElementCount).toBe(1)
    const open = portal.querySelector<HTMLButtonElement>('[data-testid="workspace-agent-open"]')
    expect(open?.getAttribute('aria-label')).toBe('Open AI Chat')

    act(() => open?.click())
    expect(onToggleOpen).toHaveBeenCalledTimes(1)
  })

  it('leaves Open AI Chat out beside a kit editor that has its own Ask Agent', () => {
    renderTabBar(false, vi.fn(), false)
    expect(portal.childElementCount).toBe(0)
    expect(portal.querySelector('[data-testid="workspace-agent-open"]')).toBeNull()
  })

  it('keeps the open pane\'s tab bar whatever the editor offers', () => {
    renderTabBar(true, vi.fn(), false)
    expect(portal.querySelector('[data-testid="workspace-agent-collapse"]')).toBeTruthy()
  })

  it('collapses the open panel from the double-chevron control', () => {
    const onToggleOpen = vi.fn()
    renderTabBar(true, onToggleOpen)

    const collapse = portal.querySelector<HTMLButtonElement>('[data-testid="workspace-agent-collapse"]')
    expect(collapse?.querySelector('.tessera-icon-chevrons-right')).toBeTruthy()

    act(() => collapse?.click())
    expect(onToggleOpen).toHaveBeenCalledTimes(1)
  })

  it('closes a chat tab without requesting session deletion', () => {
    const onCloseSession = vi.fn()
    const session: AgentSession = {
      id: 7,
      user_id: 1,
      title: 'Saved chat',
      created_at: '2026-08-16T10:00:00.000Z',
      updated_at: '2026-08-16T10:00:00.000Z',
    }

    act(() => {
      root = createRoot(container)
      root.render(createElement(WorkspaceAgentTabBar, {
        portal,
        open: true,
        activeSessionId: session.id,
        sessions: [session],
        openSessions: [session],
        historyOpen: false,
        onToggleOpen: vi.fn(),
        onCreateSession: vi.fn(),
        onCloseSession,
        onSelectSession: vi.fn(),
        onToggleHistory: vi.fn(),
      }))
    })

    const close = portal.querySelector<HTMLButtonElement>('.workspace-agent-tab-close')
    act(() => close?.click())

    expect(onCloseSession).toHaveBeenCalledWith(session)
  })

  it('keeps a closed tab available in chat history', () => {
    const session: AgentSession = {
      id: 8,
      user_id: 1,
      title: 'Retained chat',
      created_at: '2026-08-16T10:00:00.000Z',
      updated_at: new Date().toISOString(),
    }

    act(() => {
      root = createRoot(container)
      root.render(createElement(WorkspaceAgentTabBar, {
        portal,
        open: true,
        activeSessionId: null,
        sessions: [session],
        openSessions: [],
        historyOpen: true,
        onToggleOpen: vi.fn(),
        onCreateSession: vi.fn(),
        onCloseSession: vi.fn(),
        onSelectSession: vi.fn(),
        onToggleHistory: vi.fn(),
      }))
    })

    expect(portal.querySelector('[role="tab"]')).toBeNull()
    expect(portal.querySelector('.workspace-agent-sidebar-history-item')?.textContent)
      .toContain('Retained chat')
  })
})
