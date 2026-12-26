import { useCallback } from 'react'
import type { AgentSession } from '@/api/agent'
import { carryOverDrafts } from '@/features/agent/lib/agentChatCarryOver'
import { nameAgentChats } from '@/features/agent/lib/agentChatStorage'
import type { useAgentChatHistories } from './useAgentChatHistories'
import type { useAgentComposerDrafts } from './useAgentComposerDrafts'
import type { useAgentDocumentContexts } from './useAgentDocumentContexts'
import type { AgentWorkspace } from './useAgentWorkspace'

/** Takes the workspace's chats as the runtime lists them: what this computer kept of each is there with it. */
export function useAgentListedChats({ workspace, composer, documents, histories }: {
  workspace: AgentWorkspace
  composer: ReturnType<typeof useAgentComposerDrafts>
  documents: ReturnType<typeof useAgentDocumentContexts>
  histories: ReturnType<typeof useAgentChatHistories>
}) {
  const { loadComposerDrafts } = composer
  const { loadDocumentContexts } = documents
  const { loadChatHistories } = histories

  return useCallback((sessions: AgentSession[]) => {
    nameAgentChats(sessions)
    carryOverDrafts(workspace.root, sessions)
    const ids = sessions.map((session) => session.id)
    loadComposerDrafts(ids)
    loadDocumentContexts(ids)
    loadChatHistories(ids)
  }, [loadChatHistories, loadComposerDrafts, loadDocumentContexts, workspace])
}
