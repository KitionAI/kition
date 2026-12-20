import i18next from 'i18next'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { listAgentSessionEvents, type AgentSession } from '@/api/agent'
import {
  agentChatFirstMessage,
  agentChatText,
  agentChatTitle,
  agentChatTitleFromMessage,
  readAgentChatIndexForWorkspace,
  writeAgentChatIndexEntry,
  type AgentChatIndexEntry,
} from '@/features/agent/lib/agentChatIndex'
import {
  applySessionEvent,
  emptyAgentSessionView,
  SESSION_EVENTS_PAGE,
  type AgentSessionView,
} from '@/features/agent/lib/agentSessionView'
import { notify } from '@/lib/notify'

/** How long a deleted chat can be brought back before the runtime deletes it. */
export const AGENT_CHAT_UNDO_MS = 5000

type UseAgentChatIndexOptions = {
  rootPath: string
  /** The workspace's chats, as the runtime lists them. */
  sessions: AgentSession[]
  /** The chats whose log is read, by session id. */
  views: Record<number, AgentSessionView>
  /** The message each chat just sent, until its turn is logged. */
  pendingUserText: Record<number, string>
  /** Deletes a chat in the runtime; false when it could not. */
  deleteChat: (sessionId: number) => Promise<boolean>
}

/** A chat's log, read page by page, as the text its search reads. */
async function readChatText(sessionId: number) {
  let view = emptyAgentSessionView()
  for (;;) {
    const cursor = view.cursor
    const items = (await listAgentSessionEvents(sessionId, cursor)).items || []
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

/**
 * AI Chat's history of a workspace's chats: each chat's title (from its first message, trimmed here with no model
 * call, or the person's rename), its pin, the text its search reads, and delete with undo: a deleted chat is hidden
 * at once and deleted in the runtime only after `AGENT_CHAT_UNDO_MS`, unless Undo in its notice brings it back.
 */
export function useAgentChatIndex({ rootPath, sessions, views, pendingUserText, deleteChat }: UseAgentChatIndexOptions) {
  const [entries, setEntries] = useState<Record<number, AgentChatIndexEntry>>(() => readAgentChatIndexForWorkspace(rootPath))
  const entriesRef = useRef(entries)
  const rootRef = useRef(rootPath)
  const [deleting, setDeleting] = useState<Set<number>>(() => new Set())
  const deleteTimers = useRef(new Map<number, ReturnType<typeof setTimeout>>())
  // Updated after each commit, so a workspace switch deletes with the workspace the chats belonged to.
  const deleteChatRef = useRef(deleteChat)
  useEffect(() => {
    deleteChatRef.current = deleteChat
  })
  // The text of chats whose log is not read here, read once for the search, with the `updated_at` it was read at.
  const [readTexts, setReadTexts] = useState<Record<number, { stamp: string; text: string }>>({})
  const readTextsRef = useRef(readTexts)
  const readingRef = useRef(false)
  const sessionsRef = useRef(sessions)
  sessionsRef.current = sessions
  const viewsRef = useRef(views)
  viewsRef.current = views

  const storeEntry = useCallback((sessionId: number, change: (entry: AgentChatIndexEntry) => AgentChatIndexEntry | undefined) => {
    const next = { ...entriesRef.current }
    const entry = change(next[sessionId] ?? {})
    if (entry && (entry.title || entry.pinned)) next[sessionId] = entry
    else delete next[sessionId]
    entriesRef.current = next
    setEntries(next)
    writeAgentChatIndexEntry(rootRef.current, sessionId, entry)
  }, [])

  const deleteNow = useCallback((sessionId: number) => {
    deleteTimers.current.delete(sessionId)
    const root = rootRef.current
    void deleteChatRef.current(sessionId).then((deleted) => {
      if (deleted) writeAgentChatIndexEntry(root, sessionId, undefined)
      if (rootRef.current !== root) return
      if (deleted) {
        const next = { ...entriesRef.current }
        delete next[sessionId]
        entriesRef.current = next
        setEntries(next)
      }
      setDeleting((current) => without(current, sessionId))
    })
  }, [])

  // Another workspace: its own titles and pins. A chat deleted a moment ago is deleted now, not forgotten.
  useEffect(() => {
    rootRef.current = rootPath
    entriesRef.current = readAgentChatIndexForWorkspace(rootPath)
    setEntries(entriesRef.current)
    readTextsRef.current = {}
    setReadTexts({})
    setDeleting(new Set())
    const timers = deleteTimers.current
    return () => {
      for (const [sessionId, timer] of timers) {
        clearTimeout(timer)
        timers.delete(sessionId)
        void deleteChatRef.current(sessionId).then((deleted) => {
          if (deleted) writeAgentChatIndexEntry(rootPath, sessionId, undefined)
        })
      }
    }
  }, [rootPath])

  // An untitled chat takes its title from its first message as soon as it is sent.
  useEffect(() => {
    for (const session of sessions) {
      if (agentChatTitle(session, entriesRef.current[session.id])) continue
      const title = agentChatTitleFromMessage(agentChatFirstMessage(views[session.id]) || pendingUserText[session.id] || '')
      if (title) storeEntry(session.id, (entry) => ({ ...entry, title }))
    }
  }, [pendingUserText, sessions, storeEntry, views])

  const rename = useCallback((sessionId: number, title: string) => {
    const name = title.replace(/\s+/g, ' ').trim()
    if (name) storeEntry(sessionId, (entry) => ({ ...entry, title: name }))
  }, [storeEntry])

  const togglePin = useCallback((sessionId: number) => {
    storeEntry(sessionId, (entry) => ({ ...entry, pinned: !entry.pinned || undefined }))
  }, [storeEntry])

  const undoDelete = useCallback((sessionId: number) => {
    const timer = deleteTimers.current.get(sessionId)
    if (timer === undefined) return
    clearTimeout(timer)
    deleteTimers.current.delete(sessionId)
    setDeleting((current) => without(current, sessionId))
    notify.dismiss(`agent-chat-delete-${sessionId}`)
  }, [])

  const remove = useCallback((session: AgentSession) => {
    if (deleteTimers.current.has(session.id)) return
    setDeleting((current) => new Set(current).add(session.id))
    deleteTimers.current.set(session.id, setTimeout(() => deleteNow(session.id), AGENT_CHAT_UNDO_MS))
    const title = agentChatTitle(session, entriesRef.current[session.id]) || i18next.t('chatHistory.untitled', { ns: 'agent' })
    notify.info(i18next.t('chatHistory.deleted', { ns: 'agent', title }), {
      id: `agent-chat-delete-${session.id}`,
      duration: AGENT_CHAT_UNDO_MS,
      action: { label: i18next.t('chatHistory.undo', { ns: 'agent' }), onClick: () => undoDelete(session.id) },
    })
  }, [deleteNow, undoDelete])

  /** Reads the logs of the chats not read here yet (or changed since), one at a time, so the search finds their messages. */
  const loadContent = useCallback(async () => {
    if (readingRef.current) return
    readingRef.current = true
    const root = rootRef.current
    try {
      for (const session of sessionsRef.current) {
        const stamp = String(session.updated_at)
        if (viewsRef.current[session.id] || readTextsRef.current[session.id]?.stamp === stamp) continue
        const text = await readChatText(session.id).catch(() => null)
        if (rootRef.current !== root) return
        if (text === null) continue
        readTextsRef.current = { ...readTextsRef.current, [session.id]: { stamp, text } }
        setReadTexts(readTextsRef.current)
      }
    } finally {
      readingRef.current = false
    }
  }, [])

  const visibleSessions = useMemo(
    () => (deleting.size ? sessions.filter((session) => !deleting.has(session.id)) : sessions),
    [deleting, sessions],
  )
  const titleOf = useCallback((session: Pick<AgentSession, 'id' | 'title'>) => agentChatTitle(session, entries[session.id]), [entries])
  const isPinned = useCallback((sessionId: number) => Boolean(entries[sessionId]?.pinned), [entries])
  const contentOf = useCallback(
    (sessionId: number) => (views[sessionId] ? agentChatText(views[sessionId]) : readTexts[sessionId]?.text ?? ''),
    [readTexts, views],
  )

  return { sessions: visibleSessions, titleOf, isPinned, contentOf, rename, togglePin, remove, loadContent }
}

export type AgentChatIndex = ReturnType<typeof useAgentChatIndex>
