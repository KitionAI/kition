import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useWorkspaceAgentPanel } from './useWorkspaceAgentPanel'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

type Options = Parameters<typeof useWorkspaceAgentPanel>[0]
type Api = ReturnType<typeof useWorkspaceAgentPanel>

let container: HTMLDivElement
let root: Root | null = null
let latest: Api | null = null

function Harness({ options }: { options: Options }) {
  latest = useWorkspaceAgentPanel(options)
  return null
}

async function mount() {
  const createNewAgentChat = vi.fn().mockResolvedValue(null)
  const options: Options = {
    rootPath: '/test/issue-90',
    agentSessions: [],
    refreshAgentSessions: vi.fn().mockResolvedValue(undefined),
    createNewAgentChat,
    openAgentSession: vi.fn().mockResolvedValue(undefined),
    pendingFocusedSessionId: null,
    clearPendingFocusedSessionId: vi.fn(),
    agentSidebarWidth: 360,
  }
  await act(async () => root!.render(createElement(Harness, { options })))
  return { createNewAgentChat }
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

// Issue #90: the panel started its chats with the open document attached, so the chip kept it.
describe('useWorkspaceAgentPanel new chats (issue #90)', () => {
  it('issue #90: the first chat of an opened panel does not attach the open document', async () => {
    const { createNewAgentChat } = await mount()
    await act(async () => latest!.setOpen(true))

    expect(createNewAgentChat).toHaveBeenCalledOnce()
    expect(createNewAgentChat).toHaveBeenCalledWith({ focusTab: true })
  })

  it('issue #90: New chat does not attach the open document', async () => {
    const { createNewAgentChat } = await mount()
    await act(async () => latest!.createChat())

    expect(createNewAgentChat).toHaveBeenCalledWith({ focusTab: true })
    for (const [options] of createNewAgentChat.mock.calls) {
      expect(options).not.toHaveProperty('documentPaths')
    }
  })
})
