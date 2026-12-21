import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { AgentSession } from '@/api/agent'
import { useWorkspaceAgentPanel } from './useWorkspaceAgentPanel'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

type Options = Parameters<typeof useWorkspaceAgentPanel>[0]

let container: HTMLDivElement
let root: Root | null = null
let latest: ReturnType<typeof useWorkspaceAgentPanel> | null = null

function Harness({ options }: { options: Options }) {
  latest = useWorkspaceAgentPanel(options)
  return null
}

function chat(id: number): AgentSession {
  return { id, user_id: 1, title: 'Notes', agent: 'kition', created_at: 1, updated_at: 1 }
}

/** The panel of a workspace whose chats are `agentSessions`; `render` shows it with changes. */
async function mount(overrides: Partial<Options>) {
  const createNewAgentChat = vi.fn(async () => null)
  const options: Options = {
    rootPath: '/a',
    agentSessions: [],
    refreshAgentSessions: vi.fn().mockResolvedValue(undefined),
    createNewAgentChat,
    openAgentSession: vi.fn().mockResolvedValue(undefined),
    pendingFocusedSessionId: null,
    clearPendingFocusedSessionId: vi.fn(),
    activeDocumentPath: '',
    followAgentOpenDocument: vi.fn(),
    agentSidebarWidth: 360,
    ...overrides,
  }
  let shown = options
  const render = (changes: Partial<Options>) => act(async () => {
    shown = { ...shown, ...changes }
    root!.render(createElement(Harness, { options: shown }))
  })
  await render({})
  return { render, createNewAgentChat }
}

beforeEach(() => {
  window.localStorage.clear()
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  latest = null
  container.remove()
})

describe('useWorkspaceAgentPanel first chat and deleted chats', () => {
  it('starts no chat in a workspace emptied by a delete waiting for Undo, and starts one in an empty workspace shown next', async () => {
    const { render, createNewAgentChat } = await mount({ agentSessions: [chat(1)] })
    await act(async () => latest!.setOpen(true))
    // The only chat of A is deleted: hidden while its Undo lasts.
    await render({ agentSessions: [], deletingChats: 1 })
    expect(createNewAgentChat).not.toHaveBeenCalled()

    // B, with no chats, opens with the panel still open.
    await render({ rootPath: '/b', agentSessions: [], deletingChats: 0 })
    expect(createNewAgentChat).toHaveBeenCalledOnce()
    expect(createNewAgentChat).toHaveBeenCalledWith({ focusTab: true })
  })
})
