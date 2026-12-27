import { useCallback, useRef } from 'react'
import type { AgentSession } from '@/api/agent'
import { carryOverDrafts } from '@/features/agent/lib/agentChatCarryOver'
import { nameAgentChats } from '@/features/agent/lib/agentChatStorage'
import type { useAgentChatHistories } from './useAgentChatHistories'
import type { useAgentComposerDrafts } from './useAgentComposerDrafts'
import type { useAgentDocumentContexts } from './useAgentDocumentContexts'
import type { useAgentReceipts } from './useAgentReceipts'
import type { AgentWorkspace } from './useAgentWorkspace'

/**
 * Takes the workspace's chats as the runtime lists them: what this computer kept of each is there with it, and one
 * that is open here and has gone on elsewhere (another window, another computer) shows what came to it.
 */
export function useAgentListedChats({ workspace, receipts, composer, documents, histories }: {
  workspace: AgentWorkspace
  receipts: ReturnType<typeof useAgentReceipts>
  composer: ReturnType<typeof useAgentComposerDrafts>
  documents: ReturnType<typeof useAgentDocumentContexts>
  histories: ReturnType<typeof useAgentChatHistories>
}) {
  const { agentBusySessions, viewOf, syncSessionEvents } = receipts
  const { loadComposerDrafts } = composer
  const { loadDocumentContexts } = documents
  const { loadChatHistories } = histories
  const busyRef = useRef(agentBusySessions)
  busyRef.current = agentBusySessions

  return useCallback((sessions: AgentSession[]) => {
    nameAgentChats(workspace.root, sessions)
    carryOverDrafts(workspace.root, sessions)
    const ids = sessions.map((session) => session.id)
    loadComposerDrafts(ids)
    loadDocumentContexts(ids)
    loadChatHistories(ids)
    for (const { id, last_event = -1 } of sessions) {
      const view = viewOf(id)
      // A turn that runs here brings its events itself, and with them what they ask for.
      if (!view || view.cursor >= last_event || busyRef.current.has(id)) continue
      // A read that fails is made again with the next list.
      void syncSessionEvents(id).catch(() => undefined)
    }
  }, [loadChatHistories, loadComposerDrafts, loadDocumentContexts, syncSessionEvents, viewOf, workspace])
}
