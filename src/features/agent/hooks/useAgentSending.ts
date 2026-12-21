import { useCallback, useRef } from 'react'
import i18next from 'i18next'
import { cancelAgentTurn } from '@/api/agent'
import type { AgentSendFailure } from '@/features/agent/lib/agentTurnError'
import { prepareAgentDocumentForTurn } from '@/features/agent/lib/agentDocumentEditing'
import { sessionAgentId } from '@/features/agent/lib/agentDefault'
import { composeAgentMessage } from '@/features/agent/lib/agentComposerInput'
import { ensurePortalAccountSessionRestored } from '@/services/portalAccount'
import type { AgentTurnSnapshot } from './useAgentDocumentContexts'
import { CHAT_DELETED, useAgentTurnStream, type AgentSendFollowup, type AgentSendingOptions } from './useAgentTurnStream'

/**
 * Sends a chat's messages and follows each turn's stream: the composer's message, a queued one
 * once the turn before it ends, a follow-up (an approval, a context action), and Stop.
 */
export function useAgentSending({
  workspace, onError, onFeedback, ensureHostedAccountReady, onWorkspaceArtifactsSaved, prepareActiveDocument,
  chats, receipts, documents, composer,
}: Omit<AgentSendingOptions, 'getTurnContext'>) {
  const { streamTurn, abortStream, abortAllStreams } = useAgentTurnStream({
    onFeedback, onWorkspaceArtifactsSaved, chats, receipts, documents, composer,
  })
  const { agentSessions, selectedAgentModel } = chats
  const { agentBusySessions, markSessionBusy, setSendFailure, setPendingUserText, clearResyncTimers } = receipts
  const { takeAgentTurn, isOpenDocumentDismissed } = documents
  const {
    agentDrafts, agentPastedTexts, storeAgentDraft, setQueueHeld, removePastedTexts, restoreComposer,
  } = composer
  const agentSendInFlightSessions = useRef<Set<number>>(new Set())
  // The latest message each session sent visibly, as sent, for Retry.
  const agentLastSentRef = useRef<Record<number, string>>({})

  const sendAgentMessage = useCallback(async (sessionId: number, followup?: AgentSendFollowup) => {
    // The composer's send carries the typed draft and the texts pasted as chips.
    const fromComposer = followup?.content === undefined
    const typedDraft = agentDrafts[sessionId] ?? ''
    const pastedTexts = fromComposer ? agentPastedTexts[sessionId] ?? [] : []
    const content = fromComposer
      ? composeAgentMessage(typedDraft, pastedTexts)
      : (followup?.content ?? '').trim()
    // Double sends are blocked for this session only; other sessions run on their own.
    if (
      !content ||
      agentBusySessions.has(sessionId) ||
      agentSendInFlightSessions.current.has(sessionId)
    ) {
      return
    }

    // An external agent brings its own model and sign-in.
    const external = sessionAgentId(agentSessions.find((item) => item.id === sessionId)) !== 'kition'
    const runtimeModel = external ? undefined : selectedAgentModel?.runtimeModel
    const startedAt = Date.now()
    // A hidden follow-up (an approval, a context action) has no message of its own to show or send again.
    const shownContent = followup?.hideUserMessage ? '' : content
    // Agent errors stay in the panel, as the turn's error card; the shell's toasts are for everything else.
    const failSend = (message: string, rest: Partial<AgentSendFailure> = {}) => setSendFailure(sessionId, {
      content: shownContent, message, turn: null, startedAt, at: Date.now(), ...rest,
    })
    setSendFailure(sessionId, null)
    if (!external && (!runtimeModel || !selectedAgentModel)) {
      failSend(i18next.t('turnError.cause.model', { ns: 'agent' }), { cause: 'model' })
      setQueueHeld(sessionId, true)
      return
    }
    agentSendInFlightSessions.current.add(sessionId)
    if (shownContent) agentLastSentRef.current[sessionId] = shownContent
    // A switch of workspace during an await below ends this send: the reset has cleared its state, and what
    // it would resolve or store belongs to the workspace before.
    const generation = workspace.generation
    const switched = () => workspace.generation !== generation
    // A delete of the chat during an await ends the send too, with nothing of it kept: no draft back in the
    // composer, no hold on the queue. The chat's state is let go here, as the runtime may refuse the delete.
    const ended = () => {
      if (switched()) return true
      if (!workspace.deletedChats.has(sessionId)) return false
      agentSendInFlightSessions.current.delete(sessionId)
      setPendingUserText(sessionId, '')
      markSessionBusy(sessionId, false)
      return true
    }
    // The workspace the send's draft belongs to, so a draft put back never lands in another one.
    const draftsRoot = workspace.root

    // What the turn is about is taken once, when Send is pressed: the open document and the chat's documents
    // then. A tab that becomes active while the turn gets ready (the account check, the log sync) is not it.
    let turn: AgentTurnSnapshot
    try {
      turn = followup?.turn ?? await takeAgentTurn(sessionId)
    } catch (error) {
      if (ended()) return
      agentSendInFlightSessions.current.delete(sessionId)
      setQueueHeld(sessionId, true)
      onError((error instanceof Error && error.message) || i18next.t('turnError.cause.other', { ns: 'agent' }))
      return
    }
    if (ended()) return
    // The open document the person took out of this chat is not saved for the turn.
    const documentPrepared = await prepareAgentDocumentForTurn({
      prepare: isOpenDocumentDismissed(sessionId, turn.activeDocumentPath) ? undefined : prepareActiveDocument,
      onError,
    })
    if (ended()) return
    if (!documentPrepared) {
      agentSendInFlightSessions.current.delete(sessionId)
      setQueueHeld(sessionId, true)
      return
    }

    if (fromComposer || agentDrafts[sessionId]?.trim() === content) storeAgentDraft(sessionId, '')
    if (pastedTexts.length) removePastedTexts(sessionId)
    // A send of the person's lets the queue go on after this turn.
    setQueueHeld(sessionId, false)
    if (!followup?.hideUserMessage) setPendingUserText(sessionId, content)
    onError('')
    onFeedback('')

    const rollbackPendingSend = () => {
      setPendingUserText(sessionId, '')
      if (fromComposer) restoreComposer(draftsRoot, sessionId, typedDraft, pastedTexts)
    }

    if (!external && selectedAgentModel?.providerKind === 'kition_console') {
      try {
        if (ensureHostedAccountReady) {
          const ready = await ensureHostedAccountReady()
          if (ended()) return
          if (!ready) {
            agentSendInFlightSessions.current.delete(sessionId)
            rollbackPendingSend()
            setQueueHeld(sessionId, true)
            return
          }
        } else {
          await ensurePortalAccountSessionRestored()
        }
      } catch (error) {
        if (ended()) return
        agentSendInFlightSessions.current.delete(sessionId)
        rollbackPendingSend()
        setQueueHeld(sessionId, true)
        const message = error instanceof Error ? error.message : ''
        // The draft is back in the composer, so the card offers no Retry of its own.
        failSend(message || i18next.t('turnError.cause.signIn', { ns: 'agent' }), {
          content: '',
          cause: message ? undefined : 'signIn',
        })
        return
      }
    }
    markSessionBusy(sessionId, true)
    try {
      // Stop before the message went out: it is back in the composer, as a send that did not go out.
      const outcome = await streamTurn(sessionId, { content, external, runtimeModel, followup, turn, failSend, switched, ended })
      if (outcome === 'stopped') rollbackPendingSend()
    } finally {
      if (!switched()) {
        agentSendInFlightSessions.current.delete(sessionId)
        markSessionBusy(sessionId, false)
      }
    }
  }, [
    agentBusySessions,
    agentDrafts,
    agentPastedTexts,
    agentSessions,
    ensureHostedAccountReady,
    isOpenDocumentDismissed,
    markSessionBusy,
    onError,
    onFeedback,
    prepareActiveDocument,
    removePastedTexts,
    restoreComposer,
    selectedAgentModel,
    setPendingUserText,
    setQueueHeld,
    setSendFailure,
    storeAgentDraft,
    streamTurn,
    takeAgentTurn,
    workspace,
  ])

  /** Whether a send of the chat is on its way or its turn runs. */
  const isSending = useCallback((sessionId: number) => (
    agentBusySessions.has(sessionId) || agentSendInFlightSessions.current.has(sessionId)
  ), [agentBusySessions])

  /** Whether a send of the chat is on its way, read as it is now (outside a render). */
  const isSendInFlight = useCallback((sessionId: number) => agentSendInFlightSessions.current.has(sessionId), [])

  /** The message the chat sent last, as sent (with its pasted texts). */
  const lastSentOf = useCallback((sessionId: number): string | undefined => agentLastSentRef.current[sessionId], [])

  const stopAgentMessage = useCallback((sessionId: number) => {
    // Esc or Stop: what was queued waits until the person sends again.
    setQueueHeld(sessionId, true)
    // The runtime stops the turn (an external agent too); the stream then ends.
    void Promise.resolve().then(() => cancelAgentTurn(sessionId)).catch(() => undefined)
    abortStream(sessionId)
    markSessionBusy(sessionId, false)
    onFeedback('Agent task stopped')
  }, [abortStream, markSessionBusy, onFeedback, setQueueHeld])

  /**
   * Ends the chat's send here (the chat is being deleted), without asking the runtime to stop: a send waiting (the
   * account, the log) ends, and a turn stopped so shows no error and holds no queue.
   */
  const abortSending = useCallback((sessionId: number) => {
    workspace.deletedChats.add(sessionId)
    abortStream(sessionId, CHAT_DELETED)
    clearResyncTimers(sessionId)
  }, [abortStream, clearResyncTimers, workspace])

  /** The runtime kept a chat it was asked to delete: its sends go on, and its queue is as it was. */
  const keepSending = useCallback((sessionId: number) => {
    workspace.deletedChats.delete(sessionId)
  }, [workspace])

  /** Another workspace: every stream of the last one ends. */
  const resetSending = useCallback(() => {
    abortAllStreams()
    agentSendInFlightSessions.current.clear()
    agentLastSentRef.current = {}
  }, [abortAllStreams])

  /** A deleted chat: nothing of its sends stays. */
  const forgetSending = useCallback((sessionId: number) => {
    delete agentLastSentRef.current[sessionId]
    agentSendInFlightSessions.current.delete(sessionId)
  }, [])

  return {
    sendAgentMessage,
    stopAgentMessage,
    isSending,
    isSendInFlight,
    lastSentOf,
    abortSending,
    keepSending,
    resetSending,
    forgetSending,
  }
}
