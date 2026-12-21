import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

type TabBarProps = Record<string, unknown>
let lastTabBarProps: TabBarProps = {}
vi.mock('@/features/workspace/components/WorkspaceAgentTabBar', () => ({
  WorkspaceAgentTabBar: (props: TabBarProps) => {
    lastTabBarProps = props
    return null
  },
}))

// The kit editor shown now, as KitFrame registers it (kitConnections).
let activeKit: { path: string } | null = null
const activeKitListeners = new Set<() => void>()
vi.mock('@/features/kits/public', () => ({
  activeKitDocument: () => activeKit,
  subscribeActiveKitDocument: (listener: () => void) => {
    activeKitListeners.add(listener)
    return () => activeKitListeners.delete(listener)
  },
}))

import type { AgentSession } from '@/api/agent'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'

import { agentSessionReference, showsAgentLauncher, WorkspaceAgentChrome, type WorkspaceAgentPanelState } from './WorkspaceAgentChrome'

const kitTab = { id: 'file-viewer:Deck.kslide', type: 'file-viewer', path: 'Deck.kslide', title: 'Deck', format: 'kslide' } as unknown as WorkspaceTab
const galleryTab = { id: 'gallery:image', type: 'gallery', kind: 'image', title: 'Images' } as unknown as WorkspaceTab

const sessions = [{ id: 1, title: 'One' }, { id: 2, title: '' }, { id: 3, title: 'Three' }] as AgentSession[]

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

function buildPanel(overrides: Partial<WorkspaceAgentPanelState> = {}): WorkspaceAgentPanelState {
  return {
    open: true,
    setOpen: vi.fn(),
    historyOpen: false,
    setHistoryOpen: vi.fn(),
    activeSessionId: 2,
    setActiveSessionId: vi.fn(),
    activeSession: sessions[1],
    openSessions: sessions,
    toggle: vi.fn(),
    createChat: vi.fn(async () => undefined),
    showSession: vi.fn(),
    closeSessions: vi.fn(),
    ...overrides,
  } as WorkspaceAgentPanelState
}

let container: HTMLDivElement
let root: Root | null = null

beforeEach(() => {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
  lastTabBarProps = {}
  activeKit = null
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container.remove()
})

describe('WorkspaceAgentChrome', () => {
  it('routes close scopes through the panel while the pane is open', async () => {
    const panel = buildPanel()
    await act(async () => {
      root!.render(createElement(WorkspaceAgentChrome, { portal: null, panel, sessions, chats }))
    })
    const props = lastTabBarProps as {
      onCloseOtherSessions: (session: AgentSession) => void
      onCloseLeftSessions: (session: AgentSession) => void
      onCloseAllSessions: () => void
      onSelectSession: (session: AgentSession) => void
    }
    props.onCloseOtherSessions(sessions[1])
    expect(panel.closeSessions).toHaveBeenLastCalledWith([1, 3])
    props.onCloseLeftSessions(sessions[2])
    expect(panel.closeSessions).toHaveBeenLastCalledWith([1, 2])
    props.onCloseAllSessions()
    expect(panel.closeSessions).toHaveBeenLastCalledWith([1, 2, 3])
    props.onSelectSession(sessions[0])
    expect(panel.showSession).toHaveBeenCalledWith(1)
    expect(lastTabBarProps.activeSessionId).toBe(2)
    expect(lastTabBarProps.open).toBe(true)
  })

  it('tells the tab bar when the pane is closed', async () => {
    const panel = buildPanel({ open: false, activeSession: null })
    await act(async () => {
      root!.render(createElement(WorkspaceAgentChrome, { portal: null, panel, sessions, chats }))
    })
    expect(lastTabBarProps.open).toBe(false)
    expect(lastTabBarProps.onToggleOpen).toBe(panel.toggle)
    expect(lastTabBarProps.activeSessionId).toBeNull()
    expect(lastTabBarProps.showOpenButton).toBe(true)
  })

  it('hides Open AI Chat once the kit editor in front is open, and shows it again when it closes', async () => {
    const panel = buildPanel({ open: false, activeSession: null })
    await act(async () => {
      root!.render(createElement(WorkspaceAgentChrome, { portal: null, panel, sessions, activeWorkspaceTab: kitTab, chats }))
    })
    // Still opening: the kit shows no Ask Agent yet.
    expect(lastTabBarProps.showOpenButton).toBe(true)
    await act(async () => {
      activeKit = { path: 'Deck.kslide' }
      for (const listener of activeKitListeners) listener()
    })
    expect(lastTabBarProps.showOpenButton).toBe(false)
    await act(async () => {
      activeKit = null
      for (const listener of activeKitListeners) listener()
    })
    expect(lastTabBarProps.showOpenButton).toBe(true)
  })

  it('shows Open AI Chat everywhere but in front of an open kit editor', () => {
    expect(showsAgentLauncher(undefined, null)).toBe(true)
    expect(showsAgentLauncher(undefined, 'Deck.kslide')).toBe(true)
    expect(showsAgentLauncher(galleryTab, 'Deck.kslide')).toBe(true)
    expect(showsAgentLauncher(kitTab, null)).toBe(true)
    expect(showsAgentLauncher(kitTab, 'Other.kslide')).toBe(true)
    expect(showsAgentLauncher(kitTab, 'Deck.kslide')).toBe(false)
  })

  it('references a chat by title or number', () => {
    expect(agentSessionReference(sessions[0])).toBe('One')
    expect(agentSessionReference(sessions[1])).toBe('Chat #2')
  })
})
