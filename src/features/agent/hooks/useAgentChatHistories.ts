import { useCallback, useRef, useState } from 'react'
import { keptAgentChatHistories, type AgentChatHistory } from '@/features/agent/lib/agentChatHistory'
import { withoutSession } from '@/features/agent/lib/agentSessionRecords'

/**
 * Each chat's replaced turns and the conversation it was branched from (Edit, Regenerate, Branch), kept on this
 * computer.
 */
export function useAgentChatHistories() {
  const [agentChatHistories, setAgentChatHistories] = useState<Record<number, AgentChatHistory>>({})
  const agentChatHistoriesRef = useRef<Record<number, AgentChatHistory>>({})

  const show = useCallback((histories: Record<number, AgentChatHistory>) => {
    agentChatHistoriesRef.current = histories
    setAgentChatHistories(histories)
  }, [])

  const chatHistoryOf = useCallback((sessionId: number): AgentChatHistory | undefined => agentChatHistoriesRef.current[sessionId], [])

  /** Sets a chat's history and keeps it on this computer. */
  const storeChatHistory = useCallback((sessionId: number, history: AgentChatHistory) => {
    show({ ...agentChatHistoriesRef.current, [sessionId]: history })
    keptAgentChatHistories.write(sessionId, history)
  }, [show])

  /** The runtime listed these chats: their histories, as this computer kept them, unless this window has them. */
  const loadChatHistories = useCallback((sessionIds: number[]) => {
    show({ ...keptAgentChatHistories.readAll(sessionIds), ...agentChatHistoriesRef.current })
  }, [show])

  /** Another workspace: nothing of the last one's chats stays. */
  const resetChatHistories = useCallback(() => show({}), [show])

  /** A deleted chat: its history leaves this window (`forgetAgentChat` forgets the stored one). */
  const forgetChatHistory = useCallback((sessionId: number) => {
    show(withoutSession(agentChatHistoriesRef.current, sessionId))
  }, [show])

  return { agentChatHistories, chatHistoryOf, storeChatHistory, loadChatHistories, resetChatHistories, forgetChatHistory }
}
