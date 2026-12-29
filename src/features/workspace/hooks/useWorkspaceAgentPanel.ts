import { useCallback, useEffect, useMemo, useRef, useState } from 'react'

import type { useWorkspaceAgent } from '@/features/agent/public'
import {
  readWorkspaceAgentActiveSessionId,
  writeWorkspaceAgentActiveSessionId,
} from '@/features/workspace/lib/workspacePersistence'

/** How often the open panel lists the chats again: another window or another computer may have gone on with one. */
const CHATS_LISTED_EVERY_MS = 30_000

type WorkspaceAgent = ReturnType<typeof useWorkspaceAgent>
type NewChatOptions = Parameters<WorkspaceAgent['createNewAgentChat']>[0]

/** What the open panel says while it shows no chat: one is being made, it could not be made, or none is open. */
export type AgentPanelEmptyState = 'starting' | 'failed' | 'none'

type UseWorkspaceAgentPanelOptions = {
  rootPath: string
  agentSessions: WorkspaceAgent['agentSessions']
  refreshAgentSessions: WorkspaceAgent['refreshAgentSessions']
  createNewAgentChat: WorkspaceAgent['createNewAgentChat']
  openAgentSession: WorkspaceAgent['openAgentSession']
  pendingFocusedSessionId: WorkspaceAgent['pendingFocusedSessionId']
  clearPendingFocusedSessionId: WorkspaceAgent['clearPendingFocusedSessionId']
  /** The document open in the editor; '' when none is. */
  activeDocumentPath: string
  followAgentOpenDocument: WorkspaceAgent['followAgentOpenDocument']
  agentSidebarWidth: number
  /** How many chats are hidden while their delete waits for Undo (`useAgentChatIndex`): no first chat replaces them. */
  deletingChats?: number
}

function without(set: Set<number>, id: number) {
  if (!set.has(id)) return set
  const next = new Set(set)
  next.delete(id)
  return next
}

/**
 * The Agent sidebar as a panel: open/closed and history state, which
 * sessions show as tabs (closed ones are hidden, not deleted), which one is
 * active, and the per-workspace persistence of that choice. An opened panel
 * always has a chat to type in, whichever button opened it: the last one closed
 * comes back, and an empty workspace gets its first. Also publishes the
 * sidebar width as a CSS variable for the layout.
 */
export function useWorkspaceAgentPanel({
  rootPath,
  agentSessions,
  refreshAgentSessions,
  createNewAgentChat,
  openAgentSession,
  pendingFocusedSessionId,
  clearPendingFocusedSessionId,
  activeDocumentPath,
  followAgentOpenDocument,
  agentSidebarWidth,
  deletingChats = 0,
}: UseWorkspaceAgentPanelOptions) {
  const [open, setOpen] = useState(false)
  const [historyOpen, setHistoryOpen] = useState(false)
  const [activeSessionId, setActiveSessionId] = useState<number | null>(null)
  const [closedSessionIds, setClosedSessionIds] = useState<Set<number>>(() => new Set())
  /** The workspace's chat being made, or the one that could not be made; null once a chat came of it. */
  const [chatStart, setChatStart] = useState<{ rootPath: string; state: 'starting' | 'failed' } | null>(null)
  const lastClosedSessionIdRef = useRef<number | null>(null)

  const openSessions = useMemo(
    () => agentSessions.filter((session) => !closedSessionIds.has(session.id)),
    [agentSessions, closedSessionIds],
  )
  const activeSession = activeSessionId
    ? agentSessions.find((session) => session.id === activeSessionId) || null
    : null

  // The chats' documents follow the open document, whether the panel is open or not: a document taken out of
  // a chat stays out while it is open, and opening it again brings it back.
  useEffect(() => followAgentOpenDocument(activeDocumentPath), [activeDocumentPath, followAgentOpenDocument])

  // Every new chat of the workspace starts here, one at a time: a request while one is being made gets that
  // chat. Opening the panel on an empty workspace starts a chat by itself, so New chat, "Add to chat" and a
  // guide, which open the panel too, would otherwise make two. A chat being made for another workspace is not
  // this one's.
  const pendingChatRef = useRef<{ rootPath: string; chat: ReturnType<WorkspaceAgent['createNewAgentChat']> } | null>(null)
  const startChat = useCallback((options?: NewChatOptions) => {
    if (pendingChatRef.current?.rootPath === rootPath) return pendingChatRef.current.chat
    setChatStart({ rootPath, state: 'starting' })
    const chat = createNewAgentChat(options).then((session) => {
      setChatStart((current) => {
        if (current?.rootPath !== rootPath) return current
        return session ? null : { rootPath, state: 'failed' }
      })
      return session
    }).finally(() => {
      if (pendingChatRef.current?.chat === chat) pendingChatRef.current = null
    })
    pendingChatRef.current = { rootPath, chat }
    return chat
  }, [createNewAgentChat, rootPath])

  useEffect(() => {
    if (!open) {
      setHistoryOpen(false)
      // Opening the panel again tries again.
      setChatStart((current) => (current?.state === 'failed' ? null : current))
      return
    }
    void refreshAgentSessions()
    const listAgain = () => {
      if (!document.hidden) void refreshAgentSessions(undefined, { silent: true })
    }
    const timer = window.setInterval(listAgain, CHATS_LISTED_EVERY_MS)
    window.addEventListener('focus', listAgain)
    return () => {
      window.clearInterval(timer)
      window.removeEventListener('focus', listAgain)
    }
  }, [refreshAgentSessions, open])

  /** The chat an opened panel shows: the one it had, else the last one closed, else the latest. */
  const restoreChat = useCallback(() => {
    const chat = activeSession
      || openSessions[0]
      || agentSessions.find((session) => session.id === lastClosedSessionIdRef.current)
      || agentSessions[0]
    if (!chat) return
    setClosedSessionIds((current) => without(current, chat.id))
    setActiveSessionId(chat.id)
  }, [activeSession, agentSessions, openSessions])

  // Ask Agent, the empty home and the checklist only open the panel. With every chat closed it would show none, so
  // one comes back, once per open: a chat deleted while the panel is open is not replaced. Whoever opened the panel
  // for a new chat has it being made already.
  const restoredRef = useRef(false)
  useEffect(() => {
    if (!open) {
      restoredRef.current = false
      return
    }
    if (restoredRef.current) return
    restoredRef.current = true
    if (pendingChatRef.current?.rootPath !== rootPath) restoreChat()
  }, [open, restoreChat, rootPath])

  // Opening the panel on a workspace with no chats starts one, once per open and workspace. A workspace emptied by a
  // delete is not one that had none: Undo would bring the chat back beside a new one. The workspace the panel did
  // this for: another one shown while the panel stays open gets its own first chat.
  const autoCreatedChatRootRef = useRef<string | null>(null)
  useEffect(() => {
    if (!open) {
      autoCreatedChatRootRef.current = null
      return
    }
    if (deletingChats > 0) autoCreatedChatRootRef.current = rootPath
    if (activeSession || agentSessions.length > 0 || autoCreatedChatRootRef.current === rootPath) return
    autoCreatedChatRootRef.current = rootPath
    // The open document joins the chat by itself and follows the active tab; it is not attached.
    void startChat({ focusTab: true })
  }, [open, activeSession, agentSessions.length, startChat, deletingChats, rootPath])

  useEffect(() => {
    const root = document.documentElement
    if (open) {
      root.style.setProperty('--workspace-agent-sidebar-width', `${agentSidebarWidth}px`)
    } else {
      root.style.removeProperty('--workspace-agent-sidebar-width')
    }
    return () => {
      root.style.removeProperty('--workspace-agent-sidebar-width')
    }
  }, [open, agentSidebarWidth])

  const showSession = useCallback((sessionId: number) => {
    setOpen(true)
    setHistoryOpen(false)
    setClosedSessionIds((current) => without(current, sessionId))
    setActiveSessionId(sessionId)
  }, [])

  // Another surface asked to focus a session (for example a table cell's "open chat").
  useEffect(() => {
    if (!pendingFocusedSessionId) return
    showSession(pendingFocusedSessionId)
    clearPendingFocusedSessionId()
  }, [clearPendingFocusedSessionId, pendingFocusedSessionId, showSession])

  // Rehydrate the per-workspace focus when the root changes. The session list
  // itself resets inside useWorkspaceAgent.
  useEffect(() => {
    if (typeof window === 'undefined') return
    setClosedSessionIds(new Set())
    const stored = readWorkspaceAgentActiveSessionId(rootPath)
    setActiveSessionId(stored && stored > 0 ? stored : null)
  }, [rootPath])

  useEffect(() => {
    if (activeSessionId && openSessions.some((session) => session.id === activeSessionId)) return
    setActiveSessionId(openSessions[0]?.id || null)
  }, [activeSessionId, openSessions])

  useEffect(() => {
    writeWorkspaceAgentActiveSessionId(rootPath, activeSessionId)
  }, [activeSessionId, rootPath])

  useEffect(() => {
    if (!activeSession) return
    void openAgentSession(activeSession)
  }, [activeSession, openAgentSession])

  const toggle = useCallback(() => {
    if (open) {
      setOpen(false)
      setHistoryOpen(false)
      return
    }
    restoreChat()
    setOpen(true)
  }, [open, restoreChat])

  const createChat = useCallback(async () => {
    setOpen(true)
    setHistoryOpen(false)
    await startChat({ focusTab: true })
  }, [startChat])

  /** Hides the given session tabs; picks a neighbour when the active one closes; closes the panel when none remain. */
  const closeSessions = useCallback((sessionIds: number[]) => {
    const closingIds = new Set(sessionIds)
    if (!closingIds.size) return
    const activeIndex = openSessions.findIndex((session) => session.id === activeSessionId)
    lastClosedSessionIdRef.current = activeSessionId && closingIds.has(activeSessionId) ? activeSessionId : sessionIds[0]
    const remaining = openSessions.filter((session) => !closingIds.has(session.id))
    setClosedSessionIds((current) => {
      const next = new Set(current)
      closingIds.forEach((sessionId) => next.add(sessionId))
      return next
    })
    if (activeSessionId && closingIds.has(activeSessionId)) {
      const nextIndex = Math.min(Math.max(activeIndex, 0), remaining.length - 1)
      setActiveSessionId(remaining[nextIndex]?.id || null)
    }
    if (!remaining.length) {
      setOpen(false)
      setHistoryOpen(false)
    }
  }, [activeSessionId, openSessions])

  const emptyState: AgentPanelEmptyState = chatStart?.rootPath === rootPath ? chatStart.state : 'none'

  return {
    open,
    setOpen,
    emptyState,
    historyOpen,
    setHistoryOpen,
    activeSessionId,
    setActiveSessionId,
    activeSession,
    openSessions,
    toggle,
    createChat,
    startChat,
    showSession,
    closeSessions,
  }
}
