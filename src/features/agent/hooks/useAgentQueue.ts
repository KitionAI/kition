import { useCallback, useEffect } from 'react'
import { removeQueuedAgentMessage } from '@/features/agent/lib/agentMessageQueue'
import type { useAgentComposerDrafts } from './useAgentComposerDrafts'
import type { useAgentReceipts } from './useAgentReceipts'
import type { useAgentSending } from './useAgentSending'

/**
 * Sends each chat's queued messages: the next one each time a turn ends, unless the queue is held (a stopped or
 * failed turn) or its chat is being deleted, and one the person sends now.
 */
export function useAgentQueue({ composer, receipts, sending }: {
  composer: ReturnType<typeof useAgentComposerDrafts>
  receipts: ReturnType<typeof useAgentReceipts>
  sending: ReturnType<typeof useAgentSending>
}) {
  const { agentQueues, agentQueueHeld, agentSuspendedChats, updateAgentQueue } = composer
  const { agentBusySessions } = receipts
  const { sendAgentMessage, isSendInFlight } = sending

  useEffect(() => {
    for (const [key, queue] of Object.entries(agentQueues)) {
      const sessionId = Number(key)
      const next = queue[0]
      if (
        !next
        || agentQueueHeld.has(sessionId)
        || agentSuspendedChats.has(sessionId)
        || agentBusySessions.has(sessionId)
        || isSendInFlight(sessionId)
      ) continue
      updateAgentQueue(sessionId, (current) => removeQueuedAgentMessage(current, next.id))
      void sendAgentMessage(sessionId, { content: next.text, turn: next.turn })
    }
  }, [agentBusySessions, agentQueueHeld, agentQueues, agentSuspendedChats, isSendInFlight, sendAgentMessage, updateAgentQueue])

  /** Sends a queued message now, while its chat's agent is not working, and lets the rest of the queue follow. */
  const sendQueuedAgentDraft = useCallback((sessionId: number, id: string) => {
    const message = agentQueues[sessionId]?.find((item) => item.id === id)
    if (!message || agentBusySessions.has(sessionId)) return
    updateAgentQueue(sessionId, (queue) => removeQueuedAgentMessage(queue, id))
    void sendAgentMessage(sessionId, { content: message.text, turn: message.turn })
  }, [agentBusySessions, agentQueues, sendAgentMessage, updateAgentQueue])

  return { sendQueuedAgentDraft }
}
