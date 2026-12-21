import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession } from '@/api/agent'
import { WorkspaceAgentTabBar } from './WorkspaceAgentTabBar'

// The history's command list keeps the selected row in view; jsdom has no layout.
Element.prototype.scrollIntoView = vi.fn()

/** The chats' titles, pins and search, as `useAgentChatIndex` gives them: the runtime's titles, nothing pinned. */
const chats = {
  titleOf: (session: Pick<AgentSession, 'title'>) => session.title,
  isPinned: () => false,
  contentOf: () => '',
  rename: vi.fn(),
  togglePin: vi.fn(),
  remove: vi.fn(),
  loadContent: vi.fn(() => () => undefined),
}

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
      chats,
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
        chats,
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
        chats,
      }))
    })

    expect(portal.querySelector('[role="tab"]')).toBeNull()
    // The history is Tessera's popover, drawn at the end of the page.
    expect(document.querySelector('[data-testid="agent-history"] .workspace-agent-sidebar-history-item')?.textContent)
      .toContain('Retained chat')
  })

  it('names a tab by its title, and an untitled chat in the interface language', () => {
    const titled: AgentSession = { id: 11, user_id: 1, title: 'New chat', created_at: 1, updated_at: 1 }
    const untitled: AgentSession = { id: 12, user_id: 1, title: 'New chat', created_at: 1, updated_at: 1 }
    act(() => {
      root = createRoot(container)
      root.render(createElement(WorkspaceAgentTabBar, {
        portal,
        open: true,
        activeSessionId: 11,
        sessions: [titled, untitled],
        openSessions: [titled, untitled],
        historyOpen: false,
        onToggleOpen: vi.fn(),
        onCreateSession: vi.fn(),
        onCloseSession: vi.fn(),
        onSelectSession: vi.fn(),
        onToggleHistory: vi.fn(),
        chats: { ...chats, titleOf: (session: AgentSession) => (session.id === 11 ? 'Summarize the budget' : '') },
      }))
    })

    const tabs = Array.from(portal.querySelectorAll('[role="tab"]')).map((tab) => tab.textContent)
    expect(tabs).toEqual(['Summarize the budget', 'New chat'])
    expect(portal.textContent).not.toMatch(/Chat #/)
  })

  it('offers only the tab menu items that can run', () => {
    const sessions: AgentSession[] = [
      { id: 21, user_id: 1, title: 'One', created_at: 1, updated_at: 1 },
      { id: 22, user_id: 1, title: 'Two', created_at: 1, updated_at: 1 },
    ]
    act(() => {
      root = createRoot(container)
      root.render(createElement(WorkspaceAgentTabBar, {
        portal,
        open: true,
        activeSessionId: 21,
        sessions,
        openSessions: sessions,
        historyOpen: false,
        onToggleOpen: vi.fn(),
        onCreateSession: vi.fn(),
        onCloseSession: vi.fn(),
        onCloseOtherSessions: vi.fn(),
        onCloseAllSessions: vi.fn(),
        onCloseLeftSessions: vi.fn(),
        onCloseRightSessions: vi.fn(),
        onCopySessionRef: vi.fn(),
        onSelectSession: vi.fn(),
        onToggleHistory: vi.fn(),
        chats,
      }))
    })

    const tab = portal.querySelector('.workspace-agent-tab')!
    act(() => {
      tab.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }))
    })
    const items = Array.from(document.querySelectorAll('[role="menuitem"]')).map((item) => item.textContent)
    expect(items.some((label) => /Close unmodified|Close read-only/.test(label ?? ''))).toBe(false)
    expect(items).toHaveLength(6)
    expect(items[0]).toMatch(/^Close/)
    expect(items.slice(1)).toEqual([
      'Close other tabs', 'Close all tabs', 'Close tabs to the left', 'Close tabs to the right', 'Copy path/reference',
    ])
  })
})
