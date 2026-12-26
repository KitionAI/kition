import { useCallback, useRef, useState } from 'react'
import { readAgentDraftsForWorkspace, writeAgentDraftForSession } from '@/features/agent/lib/agentComposerStore'
import { agentPastedText, composeAgentMessage, type AgentPastedText } from '@/features/agent/lib/agentComposerInput'
import {
  editQueuedAgentMessage,
  enqueueAgentMessage,
  removeQueuedAgentMessage,
  type AgentQueuedMessage,
} from '@/features/agent/lib/agentMessageQueue'
import { withoutSession, withSessionFlag } from '@/features/agent/lib/agentSessionRecords'
import type { AgentTurnSnapshot } from './useAgentDocumentContexts'
import type { AgentWorkspace } from './useAgentWorkspace'

/** A queued message keeps what it is about from when it was queued. */
export type QueuedMessage = AgentQueuedMessage<AgentTurnSnapshot>

/** Puts messages not sent, and after them the draft with `pasted` (the texts pasted to it), in the chat's composer as `root` keeps it on this computer. */
function keepInComposer(root: string, sessionId: number, messages: string[], pasted = '') {
  const draft = readAgentDraftsForWorkspace(root)[sessionId] || ''
  writeAgentDraftForSession(root, sessionId, [...messages, draft, pasted].filter((text) => text.trim()).join('\n\n'))
}

/**
 * What each chat's composer holds: the typed draft (kept on this computer, under the workspace's root), the long
 * texts pasted as chips, and the messages queued while the agent works.
 */
export function useAgentComposerDrafts({ workspace, takeAgentTurn }: {
  workspace: AgentWorkspace
  takeAgentTurn: (sessionId: number) => Promise<AgentTurnSnapshot>
}) {
  const [agentDrafts, setAgentDrafts] = useState<Record<number, string>>({})
  // Long texts pasted into each chat's composer, sent after its typed message.
  const [agentPastedTexts, setAgentPastedTexts] = useState<Record<number, AgentPastedText[]>>({})
  // What the composers hold as last rendered: a switch reads them once its new chat exists, not when it was asked.
  const agentDraftsRef = useRef(agentDrafts)
  agentDraftsRef.current = agentDrafts
  const agentPastedTextsRef = useRef(agentPastedTexts)
  agentPastedTextsRef.current = agentPastedTexts
  const agentQueuesRef = useRef<Record<number, QueuedMessage[]>>({})
  // Messages typed while each chat's agent works; one is sent each time a turn ends.
  const [agentQueues, setAgentQueues] = useState<Record<number, QueuedMessage[]>>({})
  agentQueuesRef.current = agentQueues
  // Chats whose queue waits for the person: their last turn was stopped or failed.
  const [agentQueueHeld, setAgentQueueHeld] = useState<Set<number>>(() => new Set())
  // Chats deleted from the history whose Undo has not passed: their queue sends nothing.
  const [agentSuspendedChats, setAgentSuspendedChats] = useState<Set<number>>(() => new Set())

  /** Sets a chat's draft and keeps it on this computer, so it is there when the chat comes back. */
  const storeAgentDraft = useCallback((sessionId: number, value: string) => {
    setAgentDrafts((current) => (current[sessionId] || '') === value ? current : { ...current, [sessionId]: value })
    writeAgentDraftForSession(workspace.root, sessionId, value)
  }, [workspace])

  const setQueueHeld = useCallback((sessionId: number, held: boolean) => {
    setAgentQueueHeld((current) => withSessionFlag(current, sessionId, held))
  }, [])

  /** Holds a chat's queued messages while its delete waits for Undo (`true`), and lets them go again (`false`). */
  const suspendAgentChat = useCallback((sessionId: number, suspended: boolean) => {
    setAgentSuspendedChats((current) => withSessionFlag(current, sessionId, suspended))
  }, [])

  const updateAgentQueue = useCallback((sessionId: number, change: (queue: QueuedMessage[]) => QueuedMessage[]) => {
    setAgentQueues((current) => {
      const next = change(current[sessionId] || [])
      return next.length ? { ...current, [sessionId]: next } : withoutSession({ ...current }, sessionId)
    })
  }, [])

  const removePastedTexts = useCallback((sessionId: number) => {
    setAgentPastedTexts((current) => withoutSession(current, sessionId))
  }, [])

  /**
   * Queues the chat's draft (and its pasted texts) while its agent works, and empties the composer.
   * `next` (⌘↩) asks to steer the running turn; no runtime takes a message mid-turn, so it goes
   * first in the queue and is sent as soon as the turn ends.
   */
  const queueAgentDraft = useCallback((sessionId: number, options: { next?: boolean } = {}) => {
    const text = composeAgentMessage(agentDrafts[sessionId] || '', agentPastedTexts[sessionId])
    if (!text) return
    storeAgentDraft(sessionId, '')
    removePastedTexts(sessionId)
    // The message is about the documents of now, not of when the queue sends it; one without them takes
    // those of its send.
    const { generation, root } = workspace
    void takeAgentTurn(sessionId).catch(() => undefined).then((turn) => {
      if (workspace.generation !== generation) {
        keepInComposer(root, sessionId, [text])
        return
      }
      updateAgentQueue(sessionId, (queue) => enqueueAgentMessage(queue, text, { ...options, turn }))
    })
  }, [agentDrafts, agentPastedTexts, removePastedTexts, storeAgentDraft, takeAgentTurn, updateAgentQueue, workspace])

  const editQueuedAgentDraft = useCallback((sessionId: number, id: string, text: string) => {
    updateAgentQueue(sessionId, (queue) => editQueuedAgentMessage(queue, id, text))
  }, [updateAgentQueue])

  const removeQueuedAgentDraft = useCallback((sessionId: number, id: string) => {
    updateAgentQueue(sessionId, (queue) => removeQueuedAgentMessage(queue, id))
  }, [updateAgentQueue])

  const addAgentPastedText = useCallback((sessionId: number, text: string) => {
    const pasted = agentPastedText(text)
    setAgentPastedTexts((current) => ({ ...current, [sessionId]: [...(current[sessionId] || []), pasted] }))
  }, [])

  const removeAgentPastedText = useCallback((sessionId: number, id: string) => {
    setAgentPastedTexts((current) => {
      const remaining = (current[sessionId] || []).filter((item) => item.id !== id)
      return remaining.length ? { ...current, [sessionId]: remaining } : withoutSession({ ...current }, sessionId)
    })
  }, [])

  /**
   * A send that did not go out: its draft and pasted texts are back in the composer, unless it holds a new one.
   * `root` is the workspace the send's draft belongs to, so a draft put back never lands in another one.
   */
  const restoreComposer = useCallback((root: string, sessionId: number, typedDraft: string, pastedTexts: AgentPastedText[]) => {
    setAgentDrafts((current) => {
      if (current[sessionId]?.trim()) return current
      writeAgentDraftForSession(root, sessionId, typedDraft)
      return { ...current, [sessionId]: typedDraft }
    })
    if (pastedTexts.length) {
      setAgentPastedTexts((current) => ({ ...current, [sessionId]: [...pastedTexts, ...(current[sessionId] || [])] }))
    }
  }, [])

  /** A send took the queued message `queued`: it leaves the queue. */
  const takeSend = useCallback((sessionId: number, queued: QueuedMessage | undefined) => {
    if (queued) updateAgentQueue(sessionId, (queue) => removeQueuedAgentMessage(queue, queued.id))
  }, [updateAgentQueue])

  /**
   * A send that did not go out gives its message back: the typed draft and pasted texts to the composer
   * (`restoreComposer`), a queued message to the head of the queue. When its workspace was left meanwhile (`left`),
   * the message waits in the composer of the workspace it came from, before what that holds: the queue and the
   * pasted texts were put there when it was left, and were written after it.
   */
  const giveBackSend = useCallback((send: {
    root: string
    sessionId: number
    typedDraft: string
    pastedTexts: AgentPastedText[]
    queued?: QueuedMessage
  }, left: boolean) => {
    const { root, sessionId, typedDraft, pastedTexts, queued } = send
    if (left) {
      const message = composeAgentMessage(typedDraft, pastedTexts) || queued?.text || ''
      if (!message) return
      keepInComposer(root, sessionId, [message])
      // The person is back there already: the composer shows it.
      if (workspace.root === root) setAgentDrafts(readAgentDraftsForWorkspace(root))
      return
    }
    if (typedDraft || pastedTexts.length) restoreComposer(root, sessionId, typedDraft, pastedTexts)
    if (queued) updateAgentQueue(sessionId, (queue) => queue.some((item) => item.id === queued.id) ? queue : [queued, ...queue])
  }, [restoreComposer, updateAgentQueue, workspace])

  /** Whether a chat's composer holds a typed message or a pasted text, read as it is now. */
  const holdsDraft = useCallback((sessionId: number) => Boolean(
    agentDraftsRef.current[sessionId]?.trim() || agentPastedTextsRef.current[sessionId]?.length,
  ), [])

  /** Moves what a chat's composer holds now (its message and pasted texts) to another chat. */
  const moveComposerDraft = useCallback((from: number, to: number) => {
    const draft = agentDraftsRef.current[from] || ''
    if (draft.trim()) {
      storeAgentDraft(to, draft)
      storeAgentDraft(from, '')
    }
    setAgentPastedTexts((current) => {
      if (!current[from]?.length) return current
      const next = { ...current, [to]: current[from] }
      delete next[from]
      return next
    })
  }, [storeAgentDraft])

  /**
   * Another workspace: its chats' drafts, as this computer kept them; nothing pasted or queued. What was queued or
   * pasted in the workspace left (`left`) waits in its composers, for the person to send when they come back.
   */
  const resetComposerDrafts = useCallback((root: string, left: string) => {
    if (left) {
      for (const sessionId of new Set([...Object.keys(agentQueuesRef.current), ...Object.keys(agentPastedTextsRef.current)].map(Number))) {
        const typed = composeAgentMessage('', agentPastedTextsRef.current[sessionId])
        keepInComposer(left, sessionId, (agentQueuesRef.current[sessionId] || []).map((message) => message.text), typed)
      }
    }
    setAgentDrafts(readAgentDraftsForWorkspace(root))
    setAgentPastedTexts({})
    setAgentQueues({})
    setAgentQueueHeld(new Set())
    setAgentSuspendedChats(new Set())
  }, [])

  /** A deleted chat: its draft, pasted texts and queue go from this window (`forgetAgentChat` forgets the stored draft). */
  const forgetComposerDrafts = useCallback((sessionId: number) => {
    setAgentDrafts((current) => withoutSession(current, sessionId))
    setAgentPastedTexts((current) => withoutSession(current, sessionId))
    setAgentQueues((current) => withoutSession(current, sessionId))
    setQueueHeld(sessionId, false)
    suspendAgentChat(sessionId, false)
  }, [setQueueHeld, suspendAgentChat])

  return {
    agentDrafts,
    agentPastedTexts,
    agentQueues,
    agentQueueHeld,
    agentSuspendedChats,
    storeAgentDraft,
    setQueueHeld,
    suspendAgentChat,
    updateAgentQueue,
    removePastedTexts,
    queueAgentDraft,
    editQueuedAgentDraft,
    removeQueuedAgentDraft,
    addAgentPastedText,
    removeAgentPastedText,
    takeSend,
    giveBackSend,
    holdsDraft,
    moveComposerDraft,
    resetComposerDrafts,
    forgetComposerDrafts,
  }
}
