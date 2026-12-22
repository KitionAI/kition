import { useCallback } from 'react'
import i18next from 'i18next'
import type {
  AgentExecutionMode,
  AgentLocalSource,
  AgentShellApprovalDecision,
  AgentShellApprovalRequest,
} from '@/api/agent'
import { buildAgentShellApprovalFollowup } from '@/features/agent/lib/agentShellApproval'
import { replaceAgentTurns } from '@/features/agent/lib/agentChatHistory'
import type { useAgentChats } from './useAgentChats'
import type { AgentTurnSnapshot } from './useAgentDocumentContexts'
import type { useAgentReceipts } from './useAgentReceipts'
import type { useAgentSending } from './useAgentSending'

/**
 * The messages a chat sends besides the composer's: Retry, Regenerate, Edit and resend, Continue,
 * an answer to a command's approval, and a context action.
 */
export function useAgentFollowups({ chats, receipts, sending }: {
  chats: ReturnType<typeof useAgentChats>
  receipts: ReturnType<typeof useAgentReceipts>
  sending: ReturnType<typeof useAgentSending>
}) {
  const { chatHistoryOf, storeChatHistory } = chats
  const { viewOf } = receipts
  const { sendAgentMessage, isSending, lastSentOf } = sending

  /** Sends the latest turn's message again, as it was sent (`text`, as logged, when this run did not send it). */
  const retryAgentTurn = useCallback((sessionId: number, text: string) => {
    void sendAgentMessage(sessionId, { content: lastSentOf(sessionId) || text })
  }, [lastSentOf, sendAgentMessage])

  /**
   * Sends `content` in place of turn `turn` and every turn after it: those fold into "Replaced" in the chat, and the
   * agent is told to disregard them. The runtime keeps every turn of a session, so the message is a new turn. The
   * turns fold as the message goes out: a send stopped before then replaces nothing.
   */
  const replaceAgentTurnsFrom = useCallback((sessionId: number, turn: number, content: string) => {
    const view = viewOf(sessionId)
    const last = view?.turns.at(-1)
    if (!view || !last || !content.trim() || isSending(sessionId)) return
    if (!view.turns.some((each) => each.turn === turn)) return
    const replaced = replaceAgentTurns(chatHistoryOf(sessionId), turn, last.turn)
    void sendAgentMessage(sessionId, { content, replacing: true, accepted: () => storeChatHistory(sessionId, replaced) })
  }, [chatHistoryOf, isSending, sendAgentMessage, storeChatHistory, viewOf])

  /** Regenerate: sends the turn's message again, as Retry does, in place of the turn and those after it. */
  const regenerateAgentTurn = useCallback((sessionId: number, turn: number) => {
    const view = viewOf(sessionId)
    const target = view?.turns.find((each) => each.turn === turn)
    if (!target || target.source !== 'user' || !target.userText) return
    // The latest turn goes again as it was sent (with its pasted texts), as Retry sends it.
    const latest = view?.turns.at(-1)?.turn === turn
    replaceAgentTurnsFrom(sessionId, turn, (latest && lastSentOf(sessionId)) || target.userText)
  }, [lastSentOf, replaceAgentTurnsFrom, viewOf])

  /** Edit and resend: the edited message in place of the turn and those after it. */
  const editAgentMessage = useCallback((sessionId: number, turn: number, content: string) => {
    replaceAgentTurnsFrom(sessionId, turn, content.trim())
  }, [replaceAgentTurnsFrom])

  /** Asks the agent to go on with the task after an interrupt or a stop, in the same chat. */
  const continueAgentTurn = useCallback((sessionId: number) => {
    void sendAgentMessage(sessionId, { content: i18next.t('turnError.continueMessage', { ns: 'agent' }) })
  }, [sendAgentMessage])

  /** `turn`: what the message is about, when it was taken before the send (`takeAgentTurn`). */
  const sendAiComposerMessage = useCallback((
    sessionId: number,
    localSources?: AgentLocalSource[],
    turn?: AgentTurnSnapshot,
  ) => {
    void sendAgentMessage(sessionId, { localSources, turn })
  }, [sendAgentMessage])

  const respondToAgentShellApproval = useCallback((
    sessionId: number,
    request: AgentShellApprovalRequest,
    decision: AgentShellApprovalDecision,
  ) => {
    void sendAgentMessage(sessionId, {
      content: buildAgentShellApprovalFollowup(decision, request.command, request.action),
      hideUserMessage: true,
      shellApproval: {
        call_id: request.call_id,
        decision,
      },
    })
  }, [sendAgentMessage])

  const sendAgentContextAction = useCallback((
    sessionId: number,
    input: {
      content: string
      executionMode?: AgentExecutionMode
    },
  ) => {
    void sendAgentMessage(sessionId, {
      content: input.content,
      hideUserMessage: true,
      executionMode: input.executionMode,
    })
  }, [sendAgentMessage])

  return {
    retryAgentTurn,
    regenerateAgentTurn,
    editAgentMessage,
    continueAgentTurn,
    sendAiComposerMessage,
    respondToAgentShellApproval,
    sendAgentContextAction,
  }
}
