import { useCallback, useRef } from 'react'
import i18next from 'i18next'
import type { AgentExecutionMode, AgentLocalSource, AgentShellApprovalResponse } from '@/api/agent'
import { cancelAgentTurn, streamAgentMessage } from '@/api/agent'
import { AgentStreamInterruptedError, type AgentStreamNotification } from '@/api/agentStream'
import { applyStatus, emptyAgentSessionView, markInterrupted } from '@/features/agent/lib/agentSessionView'
import type { AgentEffect } from '@/features/agent/lib/agentEventEffects'
import type { AgentSendFailure } from '@/features/agent/lib/agentTurnError'
import { getAgentKitEditMode } from '@/features/agent/lib/agentKitEditMode'
import { retryWhileSessionBusy } from '@/features/agent/lib/agentSendRetry'
import { agentChatPromptContext } from '@/features/agent/lib/agentChatHistory'
import { getCurrentLocale, getLanguageNameForLocale } from '@/i18n'
import type { RuntimeWritingModel } from '@/types'
import type { useAgentChats } from './useAgentChats'
import type { QueuedMessage, useAgentComposerDrafts } from './useAgentComposerDrafts'
import type { AgentTurnSnapshot, GetAgentTurnContext, useAgentDocumentContexts } from './useAgentDocumentContexts'
import type { useAgentReceipts } from './useAgentReceipts'
import type { AgentWorkspace } from './useAgentWorkspace'

/** Why a chat's turn was stopped when the chat was deleted: its send ends without holding the queue or failing. */
const CHAT_DELETED = new DOMException('The chat was deleted', 'AbortError')

/** What a send carries besides the composer's message. */
export type AgentSendFollowup = {
  content?: string
  hideUserMessage?: boolean
  executionMode?: AgentExecutionMode
  localSources?: AgentLocalSource[]
  shellApproval?: AgentShellApprovalResponse
  /** The message replaces earlier turns (Edit, Regenerate): the agent is told which. */
  replacing?: boolean
  /** What the turn is about, when it was taken before (a queued message, a send that asked for a folder). */
  turn?: AgentTurnSnapshot
  /** The queued message this send is: it leaves the queue once the send takes it, and is put back if it does not go out. */
  queued?: QueuedMessage
  /** The message is about to go out (Edit and Regenerate then fold the turns it replaces). */
  accepted?: () => void
}

export type AgentSendingOptions = {
  workspace: AgentWorkspace
  onError: (message: string) => void
  onFeedback: (message: string) => void
  ensureHostedAccountReady?: () => Promise<boolean>
  onWorkspaceArtifactsSaved?: (sessionId: number) => Promise<void>
  prepareActiveDocument?: () => Promise<boolean>
  getTurnContext?: GetAgentTurnContext
  chats: ReturnType<typeof useAgentChats>
  receipts: ReturnType<typeof useAgentReceipts>
  documents: ReturnType<typeof useAgentDocumentContexts>
  composer: ReturnType<typeof useAgentComposerDrafts>
}

/** How a send ended: its message went out, Stop came before it did, or the send ended before (`streamTurn`). */
type AgentTurnOutcome = 'sent' | 'stopped' | 'ended'

/** One turn on its way: the message, who answers, and how a failure is shown. */
export type AgentTurnRequest = {
  content: string
  external: boolean
  runtimeModel?: RuntimeWritingModel
  followup?: AgentSendFollowup
  /** What the turn is about, taken when Send was pressed. */
  turn: AgentTurnSnapshot
  failSend: (message: string, rest?: Partial<AgentSendFailure>) => void
  /** Whether the workspace changed since the send began: what it would resolve or store belongs to the one before. */
  switched: () => boolean
  /** Whether the send ends here: the workspace changed or the chat is being deleted. */
  ended: () => boolean
  /** The send's controller, registered when Send was pressed (`openStream`), and how it is dropped. */
  stream: AgentStream
  /** The message is about to go out: nothing stops it before the request now. */
  accept: () => void
}

/** A send's controller: Stop and a delete abort it, from Send on. */
type AgentStream = { controller: AbortController; release: () => void }

/** How a turn that went out ended without a stream error, and the queue waits for the person after it. */
const HOLDING_ENDS = new Set(['failed', 'step-limit', 'cancelled'])

/**
 * Streams one turn of a chat: tells the agent about the chat and its documents, follows the
 * live events into the chat's view, and settles a stopped, interrupted or failed turn.
 */
export function useAgentTurnStream({
  workspace, onFeedback, onWorkspaceArtifactsSaved, chats, receipts, documents, composer,
}: Omit<AgentSendingOptions, 'onError' | 'ensureHostedAccountReady' | 'prepareActiveDocument' | 'getTurnContext'>) {
  const { selectedAgentModel, refreshAgentSessions, setPendingFocusedSessionId, chatHistoryOf } = chats
  const {
    viewOf, commitSessionView, setPendingUserText, syncSessionEvents, receiveNotification, resyncAfterStop,
    markAgentModifiedDocuments, markSessionBusy, clearResyncTimers,
  } = receipts
  const { agentLocalSources, refreshMentionableDocuments, turnDocuments } = documents
  const { setQueueHeld } = composer
  const agentAbortControllers = useRef<Record<number, AbortController>>({})

  /** Registers a send's controller as Send is pressed, so Stop and a delete reach it while the send gets ready. */
  const openStream = useCallback((sessionId: number): AgentStream => {
    const controller = new AbortController()
    agentAbortControllers.current[sessionId] = controller
    return {
      controller,
      release: () => {
        if (agentAbortControllers.current[sessionId] === controller) delete agentAbortControllers.current[sessionId]
      },
    }
  }, [])

  /**
   * Sends the turn and follows it to its end. `'stopped'` when Stop came before the message went out, and
   * `'ended'` when the send ended before then (another workspace, the chat deleted): the message is not sent.
   * A turn that went out and ended failed, at its step limit or cancelled holds the queue, as a stream error does.
   */
  const streamTurn = useCallback(async (sessionId: number, request: AgentTurnRequest): Promise<AgentTurnOutcome> => {
    const { content, external, runtimeModel, followup, turn: snapshot, failSend, switched, ended, accept } = request
    const { controller: abortController, release } = request.stream
    // Catch up with the log first, so live events continue from its end.
    await syncSessionEvents(sessionId).catch(() => undefined)
    if (ended()) {
      release()
      return 'ended'
    }
    if (abortController.signal.aborted) {
      release()
      setPendingUserText(sessionId, '')
      return 'stopped'
    }
    const turnsBefore = viewOf(sessionId)?.turns.length ?? 0
    let documentsChanged = false
    let outcome: AgentTurnOutcome = 'sent'

    const runEffect = (effect: AgentEffect) => {
      switch (effect.type) {
        case 'documents-modified':
          documentsChanged = true
          markAgentModifiedDocuments(effect.paths, sessionId)
          return
        case 'deliverables-saved':
          // Refresh the tree as soon as a file is saved, so the sidebar shows
          // it even if the turn later fails.
          void onWorkspaceArtifactsSaved?.(sessionId)
          void refreshMentionableDocuments()
      }
    }
    const onNotification = (notification: AgentStreamNotification) => receiveNotification(sessionId, notification, runEffect)

    try {
      const turnContext = snapshot.context
      const turn = await turnDocuments({ content, external, turn: snapshot }, ended)
      if (!turn) {
        outcome = 'ended'
        return outcome
      }
      // Stop while the turn's context was read: nothing goes out.
      if (abortController.signal.aborted) {
        outcome = 'stopped'
        return outcome
      }
      accept()
      // A branched chat carries the conversation it came from; a replacing message says what it replaced.
      const promptContext = [
        agentChatPromptContext({
          view: viewOf(sessionId) ?? emptyAgentSessionView(),
          history: chatHistoryOf(sessionId),
          external,
          replacing: followup?.replacing === true,
        }),
        turn.promptContext,
      ].filter(Boolean).join('\n\n')

      await retryWhileSessionBusy(() => streamAgentMessage({
        sessionId,
        content,
        promptContext,
        attachmentPaths: turn.attachmentPaths,
        localSources: followup?.localSources ?? agentLocalSources[sessionId] ?? [],
        activeDocumentPath: turn.requestActiveDocumentPath,
        paneContext: turnContext?.paneContext,
        taskMode: turnContext?.taskMode,
        executionMode: followup?.executionMode,
        kitEditMode: getAgentKitEditMode(),
        shellApproval: followup?.shellApproval,
        hideUserMessage: followup?.hideUserMessage === true,
        modelId: external ? '' : selectedAgentModel?.key,
        runtimeModel,
        saveMarkdown: turn.saveMarkdown,
        language: getLanguageNameForLocale(getCurrentLocale()),
        signal: abortController.signal,
        onNotification,
      }), { signal: abortController.signal })

      if (documentsChanged) {
        await refreshMentionableDocuments()
      }
      void refreshAgentSessions(undefined, { silent: true })
      setPendingFocusedSessionId(sessionId)
      const delivered = viewOf(sessionId)?.turns.at(-1)?.deliverables.at(-1)
      if (delivered) onFeedback(`Agent saved an artifact: ${delivered.path}`)
    } catch (requestError: any) {
      if (switched()) return outcome
      const canceled = requestError?.name === 'AbortError'
      const interrupted = requestError instanceof AgentStreamInterruptedError
      const view = viewOf(sessionId) ?? emptyAgentSessionView()
      commitSessionView(sessionId, canceled || interrupted
        ? markInterrupted(view)
        : applyStatus(view, 'idle'))
      // The turn this send opened, when the log has it and it has not ended.
      const openedTurn = view.turns.length > turnsBefore && !view.turns.at(-1)?.end ? view.turns.at(-1)!.turn : null
      // A turn its chat's delete stopped shows no error and leaves the queue as it was: the runtime may refuse the delete.
      if (abortController.signal.reason === CHAT_DELETED) return outcome
      // The queue waits for the person after a stopped, interrupted or failed turn.
      setQueueHeld(sessionId, true)
      if (canceled) {
        resyncAfterStop(sessionId)
      } else if (interrupted) {
        // An open turn is marked interrupted and its card offers Continue; a send without a turn gets a card here.
        if (openedTurn === null) failSend(requestError.message, { interrupted: true, cause: 'network' })
      } else {
        failSend(requestError?.message || i18next.t('timeline.event.taskFailed', { ns: 'agent' }), { turn: openedTurn })
      }
    } finally {
      if (!switched()) {
        release()
        setPendingUserText(sessionId, '')
        if (outcome !== 'stopped') await syncSessionEvents(sessionId).catch(() => undefined)
      }
    }
    if (outcome !== 'sent' || switched() || abortController.signal.reason === CHAT_DELETED) return outcome
    const view = viewOf(sessionId)
    const reason = view && view.turns.length > turnsBefore ? view.turns.at(-1)?.end?.reason : undefined
    if (reason && HOLDING_ENDS.has(reason)) setQueueHeld(sessionId, true)
    return outcome
  }, [
    agentLocalSources,
    chatHistoryOf,
    commitSessionView,
    markAgentModifiedDocuments,
    onFeedback,
    onWorkspaceArtifactsSaved,
    receiveNotification,
    refreshAgentSessions,
    refreshMentionableDocuments,
    resyncAfterStop,
    selectedAgentModel,
    setPendingFocusedSessionId,
    setPendingUserText,
    setQueueHeld,
    syncSessionEvents,
    turnDocuments,
    viewOf,
  ])

  /** Ends the chat's stream here; `reason` says why (`CHAT_DELETED`). */
  const abortStream = useCallback((sessionId: number, reason?: unknown) => {
    agentAbortControllers.current[sessionId]?.abort(reason)
    delete agentAbortControllers.current[sessionId]
  }, [])

  /** Ends every stream (another workspace). */
  const abortAllStreams = useCallback(() => {
    for (const controller of Object.values(agentAbortControllers.current)) {
      controller?.abort()
    }
    agentAbortControllers.current = {}
  }, [])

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

  return { openStream, streamTurn, stopAgentMessage, abortSending, keepSending, abortAllStreams }
}
