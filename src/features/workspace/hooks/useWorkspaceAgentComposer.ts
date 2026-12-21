/**
 * Sending from the Agent composer: a draft that names a local folder first
 * asks for read access to it, and the chosen folder is attached to the
 * session before the message goes out.
 */
import i18next from 'i18next'
import { useCallback } from 'react'

import type { AgentLocalSource, AgentSession } from '@/api/agent'
import { appendAgentLocalSource, extractAgentLocalPathReference, type useWorkspaceAgent } from '@/features/agent/public'
import { chooseAgentAnalysisDirectory } from '@/services/desktop'

type WorkspaceAgent = ReturnType<typeof useWorkspaceAgent>

type UseWorkspaceAgentComposerOptions = {
  activeSession: AgentSession | null
  agentDrafts: Record<number, string>
  agentLocalSources: Record<number, AgentLocalSource[]>
  addAgentLocalSource: (sessionId: number, source: AgentLocalSource) => void
  sendAiComposerMessage: WorkspaceAgent['sendAiComposerMessage']
  /** What a message is about now; without it, a send that asks for a folder takes it after the folder. */
  takeAgentTurn?: WorkspaceAgent['takeAgentTurn']
  setError: (message: string) => void
}

export function useWorkspaceAgentComposer({
  activeSession,
  agentDrafts,
  agentLocalSources,
  addAgentLocalSource,
  sendAiComposerMessage,
  takeAgentTurn,
  setError,
}: UseWorkspaceAgentComposerOptions) {
  const addLocalAnalysisSource = useCallback(async (suggestedPath = '') => {
    if (!activeSession) return null
    try {
      const source = await chooseAgentAnalysisDirectory(suggestedPath)
      if (source) addAgentLocalSource(activeSession.id, source)
      return source
    } catch (error) {
      setError(error instanceof Error ? error.message : i18next.t('errors.analysisFolderFailed', { ns: 'workspace' }))
      return null
    }
  }, [activeSession, addAgentLocalSource, setError])

  const sendMessage = useCallback(async (sessionId: number) => {
    const sources = agentLocalSources[sessionId] || []
    const pathReference = extractAgentLocalPathReference(agentDrafts[sessionId] || '')
    if (!sources.length && pathReference) {
      // The message is about the documents of when Send was pressed, not of when the folder is chosen.
      // One that cannot be read now is read again at the send.
      const turn = await takeAgentTurn?.(sessionId).catch(() => undefined)
      const source = await addLocalAnalysisSource(pathReference)
      if (!source) return
      const withFolder = appendAgentLocalSource(sources, source)
      if (turn) sendAiComposerMessage(sessionId, withFolder, turn)
      else sendAiComposerMessage(sessionId, withFolder)
      return
    }
    sendAiComposerMessage(sessionId)
  }, [addLocalAnalysisSource, agentDrafts, agentLocalSources, sendAiComposerMessage, takeAgentTurn])

  return { addLocalAnalysisSource, sendMessage }
}
