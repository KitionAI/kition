import i18next from 'i18next'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { listAgentSessionEvents, type AgentSession, type AgentSessionChange } from '@/api/agent'
import { deleteAgentChatOfWorkspace } from '@/features/agent/lib/agentChatDelete'
import type { AgentChatHistory } from '@/features/agent/lib/agentChatHistory'
import {
  agentChatFirstMessage,
  agentChatText,
  agentChatTitle,
  agentChatTitleFromMessage,
} from '@/features/agent/lib/agentChatIndex'
import {
  applySessionEvent,
  emptyAgentSessionView,
  SESSION_EVENTS_PAGE,
  type AgentSessionView,
} from '@/features/agent/lib/agentSessionView'
import { notify } from '@/lib/notify'
import { onDesktopLeave } from '@/services/desktopLeave'

/** How long a deleted chat can be brought back before the runtime deletes it. */
export const AGENT_CHAT_UNDO_MS = 5000

/** How many chats' logs the search reads at once. */
const CONTENT_READS = 4

type UseAgentChatIndexOptions = {
  rootPath: string
  /** The workspace's chats, as the runtime lists them. */
  sessions: AgentSession[]
  /** The chats whose log is read, by session id. */
  views: Record<number, AgentSessionView>
  /** The chats' replaced turns and the conversations they were branched from, by session id. */
  histories: Record<number, AgentChatHistory>
  /** The message each chat just sent, until its turn is logged. */
  pendingUserText: Record<number, string>
  /** Names a chat or pins it, shown at once and kept by the runtime. */
  updateChat: (session: AgentSession, change: AgentSessionChange) => Promise<void>
  /** Deletes a chat of the workspace shown in the runtime; false when it could not. */
  deleteChat: (sessionId: number) => Promise<boolean>
  /** Holds a chat's queued messages while its delete waits for Undo (`true`), and lets them go again (`false`). */
  suspendChat: (sessionId: number, suspended: boolean) => void
}

/** A chat's log, read page by page until `stopped`, as the text its search reads (without its branch); null once stopped. */
async function readChatText(sessionId: number, stopped: () => boolean) {
  let view = emptyAgentSessionView()
  for (;;) {
    const cursor = view.cursor
    const items = (await listAgentSessionEvents(sessionId, cursor)).items || []
    if (stopped()) return null
    view = items.reduce(applySessionEvent, view)
    if (items.length < SESSION_EVENTS_PAGE || view.cursor === cursor) return agentChatText(view)
  }
}

function without(set: Set<number>, id: number) {
  if (!set.has(id)) return set
  const next = new Set(set)
  next.delete(id)
  return next
}

/** The id of a deleted chat's notice, which Undo dismisses. */
const deleteNoticeId = (sessionId: number) => `agent-chat-delete-${sessionId}`

/**
 * AI Chat's history of a workspace's chats: each chat's title (from its first message, trimmed here with no model
 * call, or the person's rename) and its pin, which the runtime keeps with the chat, the text its search reads, and delete with undo: a deleted chat is hidden
 * at once, its queued messages wait, and it is deleted in the runtime only after `AGENT_CHAT_UNDO_MS`, unless Undo in
 * its notice brings it back. A delete still waiting runs at once when its workspace is left or the window leaves.
 */
export function useAgentChatIndex({
  rootPath, sessions, views, histories, pendingUserText, updateChat, deleteChat, suspendChat,
}: UseAgentChatIndexOptions) {
  const rootRef = useRef(rootPath)
  const [deleting, setDeleting] = useState<Set<number>>(() => new Set())
  // The deletes waiting for their Undo to pass, and those the runtime is running, for the window to wait on.
  const deleteTimers = useRef(new Map<number, ReturnType<typeof setTimeout>>())
  const runningDeletes = useRef(new Set<Promise<unknown>>())
  // Updated after each commit; a change or a delete in the workspace shown goes through them.
  const updateChatRef = useRef(updateChat)
  const deleteChatRef = useRef(deleteChat)
  const suspendChatRef = useRef(suspendChat)
  useEffect(() => {
    updateChatRef.current = updateChat
    deleteChatRef.current = deleteChat
    suspendChatRef.current = suspendChat
  })
  // Chats that showed a title from a message not logged yet: that title is kept once the turn is.
  const provisionalRef = useRef(new Set<number>())
  // The text of chats whose log is not read here, read for the search, with the `updated_at` it was read at.
  const [readTexts, setReadTexts] = useState<Record<number, { stamp: string; text: string }>>({})
  const readTextsRef = useRef(readTexts)
  const readingRef = useRef(new Set<number>())
  const viewsRef = useRef(views)
  viewsRef.current = views

  const track = useCallback((running: Promise<unknown>) => {
    runningDeletes.current.add(running)
    void running.finally(() => runningDeletes.current.delete(running))
  }, [])

  const deleteNow = useCallback((sessionId: number) => {
    deleteTimers.current.delete(sessionId)
    const root = rootRef.current
    track(deleteChatRef.current(sessionId).then((deleted) => {
      if (rootRef.current !== root) return
      // The runtime kept it: the chat comes back, and its queue goes on.
      if (!deleted) suspendChatRef.current(sessionId, false)
      setDeleting((current) => without(current, sessionId))
    }))
  }, [track])

  // Another workspace: a chat of the workspace left that was deleted a moment ago is deleted now, in that workspace,
  // touching nothing of the one shown next.
  useEffect(() => {
    rootRef.current = rootPath
    readTextsRef.current = {}
    setReadTexts({})
    readingRef.current = new Set()
    provisionalRef.current = new Set()
    setDeleting(new Set())
    const timers = deleteTimers.current
    return () => {
      for (const [sessionId, timer] of timers) {
        clearTimeout(timer)
        notify.dismiss(deleteNoticeId(sessionId))
        track(deleteAgentChatOfWorkspace(rootPath, sessionId))
      }
      timers.clear()
    }
  }, [rootPath, track])

  // Closing the window, quitting or reloading runs the deletes still waiting for their Undo, and waits for them.
  useEffect(() => onDesktopLeave(async () => {
    const root = rootRef.current
    for (const [sessionId, timer] of deleteTimers.current) {
      clearTimeout(timer)
      notify.dismiss(deleteNoticeId(sessionId))
      track(deleteAgentChatOfWorkspace(root, sessionId))
    }
    deleteTimers.current.clear()
    await Promise.all(runningDeletes.current)
  }), [track])

  // An untitled chat shows a title from its first message as soon as it is sent, and keeps it once the turn is logged
  // (a send that never started, such as a cancelled sign-in, leaves the chat untitled).
  const provisional = useMemo(() => {
    const titles: Record<number, string> = {}
    for (const session of sessions) {
      if (agentChatTitle(session) || agentChatFirstMessage(views[session.id])) continue
      const title = agentChatTitleFromMessage(pendingUserText[session.id] || '')
      if (title) titles[session.id] = title
    }
    return titles
  }, [pendingUserText, sessions, views])

  useEffect(() => {
    for (const id of Object.keys(provisional)) provisionalRef.current.add(Number(id))
    for (const session of sessions) {
      if (session.own_title?.trim()) continue
      // The runtime names a chat after its reply; a title shown before that stays.
      if (agentChatTitle(session) && !provisionalRef.current.has(session.id)) continue
      const title = agentChatTitleFromMessage(agentChatFirstMessage(views[session.id]))
      if (!title) continue
      provisionalRef.current.delete(session.id)
      // A first message that says what an untitled chat is called would be told again with every change.
      if (title !== session.title) void updateChatRef.current(session, { title })
    }
  }, [provisional, sessions, views])

  const rename = useCallback((sessionId: number, title: string) => {
    const name = title.replace(/\s+/g, ' ').trim()
    const session = sessions.find((each) => each.id === sessionId)
    if (name && session) void updateChatRef.current(session, { own_title: name })
  }, [sessions])

  const togglePin = useCallback((sessionId: number) => {
    const session = sessions.find((each) => each.id === sessionId)
    if (session) void updateChatRef.current(session, { pinned: !session.pinned })
  }, [sessions])

  const undoDelete = useCallback((sessionId: number) => {
    const timer = deleteTimers.current.get(sessionId)
    if (timer === undefined) return
    clearTimeout(timer)
    deleteTimers.current.delete(sessionId)
    suspendChatRef.current(sessionId, false)
    setDeleting((current) => without(current, sessionId))
    notify.dismiss(deleteNoticeId(sessionId))
  }, [])

  const remove = useCallback((session: AgentSession) => {
    if (deleteTimers.current.has(session.id)) return
    suspendChatRef.current(session.id, true)
    setDeleting((current) => new Set(current).add(session.id))
    deleteTimers.current.set(session.id, setTimeout(() => deleteNow(session.id), AGENT_CHAT_UNDO_MS))
    const title = agentChatTitle(session)
      || provisional[session.id]
      || i18next.t('chatHistory.untitled', { ns: 'agent' })
    notify.info(i18next.t('chatHistory.deleted', { ns: 'agent', title }), {
      id: deleteNoticeId(session.id),
      duration: AGENT_CHAT_UNDO_MS,
      action: { label: i18next.t('chatHistory.undo', { ns: 'agent' }), onClick: () => undoDelete(session.id) },
    })
  }, [deleteNow, provisional, undoDelete])

  /**
   * Reads the logs of the chats not read here yet (or changed since), a few at a time, so the search finds their
   * messages; a chat in `failed` is not read again, and one whose read fails is added to it. Answers the function that
   * stops reading: no other log is read, and the logs being read are kept once read, so a search started again (the
   * history opened again, the chats listed again) finds them without reading them twice. Its identity changes with the
   * chats, so a search reads the chats listed now. Another workspace drops what was being read.
   */
  const loadContent = useCallback((failed: Set<number>) => {
    const root = rootRef.current
    const reading = readingRef.current
    let stopped = false
    const isStopped = () => stopped || rootRef.current !== root
    const left = () => rootRef.current !== root
    const queue = sessions.filter((session) => !viewsRef.current[session.id]
      && readTextsRef.current[session.id]?.stamp !== String(session.updated_at)
      && !reading.has(session.id)
      && !failed.has(session.id))
    const work = async () => {
      for (let session = queue.shift(); session && !isStopped(); session = queue.shift()) {
        const stamp = String(session.updated_at)
        reading.add(session.id)
        const text = await readChatText(session.id, left).catch(() => undefined)
        reading.delete(session.id)
        if (text === null || left()) return
        if (text === undefined) {
          failed.add(session.id)
          continue
        }
        readTextsRef.current = { ...readTextsRef.current, [session.id]: { stamp, text } }
        setReadTexts(readTextsRef.current)
      }
    }
    for (let worker = 0; worker < CONTENT_READS; worker += 1) void work()
    return () => {
      stopped = true
    }
  }, [sessions])

  const visibleSessions = useMemo(
    () => (deleting.size ? sessions.filter((session) => !deleting.has(session.id)) : sessions),
    [deleting, sessions],
  )
  const titleOf = useCallback(
    (session: Pick<AgentSession, 'id' | 'title' | 'own_title'>) => agentChatTitle(session) || provisional[session.id] || '',
    [provisional],
  )
  const isPinned = useCallback(
    (sessionId: number) => sessions.some((session) => session.id === sessionId && session.pinned),
    [sessions],
  )
  const contentOf = useCallback((sessionId: number) => {
    if (views[sessionId]) return agentChatText(views[sessionId], histories[sessionId])
    return [agentChatText(undefined, histories[sessionId]), readTexts[sessionId]?.text ?? ''].filter(Boolean).join('\n')
  }, [histories, readTexts, views])

  return {
    sessions: visibleSessions,
    /** How many chats are hidden while their delete waits for Undo. */
    deletingCount: deleting.size,
    titleOf,
    isPinned,
    contentOf,
    rename,
    togglePin,
    remove,
    loadContent,
  }
}

export type AgentChatIndex = ReturnType<typeof useAgentChatIndex>
