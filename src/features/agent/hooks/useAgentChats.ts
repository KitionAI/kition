import { useCallback, useMemo, useRef, useState } from 'react'
import i18next from 'i18next'
import type { AgentId, AgentSession, AgentSessionChange, AgentStatus } from '@/api/agent'
import { createAgentSession, listAgents, listAgentSessions, updateAgentSession } from '@/api/agent'
import { emptyAgentSessionView, type AgentSessionView } from '@/features/agent/lib/agentSessionView'
import { buildAgentModelOptions, resolveAgentModelKey } from '@/features/agent/lib/agentConfig'
import { KITION_AGENT, newChatAgent, readUsedTerminals, writeUsedTerminals } from '@/features/agent/lib/agentDefault'
import {
  readAgentChatHistoriesForWorkspace,
  writeAgentChatHistoryForSession,
  type AgentChatHistory,
} from '@/features/agent/lib/agentChatHistory'
import { withoutSession } from '@/features/agent/lib/agentSessionRecords'
import type { AgentDocumentContext } from '@/features/agent/lib/agentDocumentContexts'
import { saveDesktopSettings } from '@/services/desktopSettings'
import type { DesktopSettingsState } from '@/types/desktopSettings'
import type { AgentWorkspace } from './useAgentWorkspace'

/** What a new chat starts with: documents it is about on purpose, or the documents of the chat it branches from. */
type AgentChatDocuments = {
  documentPaths?: string[]
  documentContext?: AgentDocumentContext
}

/** What the person's change took the place of, to show again when the runtime could not keep it. */
function replacedBy(change: AgentSessionChange, { own_title = '', pinned = false }: AgentSession): AgentSessionChange {
  return { ...(change.own_title === undefined ? {} : { own_title }), ...(change.pinned === undefined ? {} : { pinned }) }
}

/**
 * The chats of the workspace and who answers them: the session list, the agents and models to
 * choose from, the default agent, each chat's replaced turns and branch origin, and which
 * terminal chats are in use.
 */
export function useAgentChats({
  workspace, settings, onError, onFeedback, onSettingsSaved, agentSessionViews, agentBusySessions, viewOf,
  commitSessionView, syncSessionEvents, initialDocumentContext, startDocumentContexts, keepDocumentContextsFor,
}: {
  workspace: AgentWorkspace
  settings: DesktopSettingsState
  onError: (message: string) => void
  onFeedback: (message: string) => void
  onSettingsSaved?: (settings: DesktopSettingsState) => void
  agentSessionViews: Record<number, AgentSessionView>
  agentBusySessions: Set<number>
  viewOf: (sessionId: number) => AgentSessionView | undefined
  commitSessionView: (sessionId: number, view: AgentSessionView) => void
  syncSessionEvents: (sessionId: number) => Promise<void>
  initialDocumentContext: (documents?: AgentChatDocuments) => AgentDocumentContext
  startDocumentContexts: (sessionId: number, context: AgentDocumentContext) => void
  keepDocumentContextsFor: (root: string, sessionId: number, documents?: AgentChatDocuments) => void
}) {
  const [agentSessions, setAgentSessions] = useState<AgentSession[]>([])
  const agentSessionsRevisionRef = useRef(0)
  const [pendingFocusedSessionId, setPendingFocusedSessionId] = useState<number | null>(null)
  const [selectedAgentModelKey, setSelectedAgentModelKey] = useState('')
  const [agents, setAgents] = useState<AgentStatus[]>([KITION_AGENT])
  // Each chat's replaced turns and the conversation it was branched from (Edit, Regenerate, Branch).
  const [agentChatHistories, setAgentChatHistories] = useState<Record<number, AgentChatHistory>>({})
  const agentChatHistoriesRef = useRef<Record<number, AgentChatHistory>>({})
  const [usedTerminals, setUsedTerminals] = useState<Set<number>>(readUsedTerminals)

  const agentModelOptions = useMemo(() => buildAgentModelOptions(settings), [settings])
  const resolvedAgentModelKey = useMemo(
    () => resolveAgentModelKey(settings, agentModelOptions, selectedAgentModelKey),
    [agentModelOptions, selectedAgentModelKey, settings],
  )
  const selectedAgentModel = agentModelOptions.find((option) => option.key === resolvedAgentModelKey) || null

  const chatHistoryOf = useCallback((sessionId: number): AgentChatHistory | undefined => agentChatHistoriesRef.current[sessionId], [])

  /** Sets a chat's history and keeps it on this computer; `undefined` forgets it. */
  const storeChatHistory = useCallback((sessionId: number, history: AgentChatHistory | undefined) => {
    const next = { ...agentChatHistoriesRef.current }
    if (history) next[sessionId] = history
    else delete next[sessionId]
    agentChatHistoriesRef.current = next
    setAgentChatHistories(next)
    writeAgentChatHistoryForSession(workspace.root, sessionId, history)
  }, [workspace])

  const defaultAgent = settings.agents?.defaultAgent ?? 'kition'

  /** Keeps `agent` as the one new conversations start with (Settings › Local agents shows it). */
  const rememberDefaultAgent = useCallback((agent: AgentId) => {
    if (agent === defaultAgent) return
    const next = structuredClone(settings)
    next.agents = { ...next.agents, defaultAgent: agent }
    // The switch itself does not wait for this: a failed save only leaves the old default.
    void (async () => {
      try {
        const saved = await saveDesktopSettings(next)
        onSettingsSaved?.(saved)
      } catch {
        // Kept for this window only.
      }
    })()
  }, [defaultAgent, onSettingsSaved, settings])

  const handleAgentModelChange = useCallback(async (value: string) => {
    setSelectedAgentModelKey(value)
    const option = agentModelOptions.find((item) => item.key === value)
    if (!option) {
      return
    }

    const next = structuredClone(settings)
    next.models.activeProvider = option.providerKind
    next.models.selectedModelByProvider[option.providerKind] = option.modelName
    const saved = await saveDesktopSettings(next)
    onSettingsSaved?.(saved)
  }, [agentModelOptions, onSettingsSaved, settings])

  const refreshAgentSessions = useCallback(async (
    preferredSessionId?: number,
    options: { silent?: boolean } = {},
  ) => {
    const revisionAtStart = agentSessionsRevisionRef.current
    try {
      const response = await listAgentSessions()
      if (agentSessionsRevisionRef.current !== revisionAtStart) {
        return
      }
      setAgentSessions(response.items || [])
      if (preferredSessionId) {
        setPendingFocusedSessionId(preferredSessionId)
      }
    } catch (requestError: any) {
      if (!options.silent) {
        onError(requestError?.message || i18next.t('errors.loadSessions', { ns: 'agent' }))
      }
    }
  }, [onError])

  /**
   * Names a chat or pins it: shown at once, and kept with the chat by the runtime. A change of the person's that the
   * runtime could not keep is taken back and said; the title taken from a first message only stays unkept.
   */
  const updateAgentChat = useCallback(async (session: AgentSession, change: AgentSessionChange) => {
    const generation = workspace.generation
    const show = (shown: AgentSessionChange) => {
      agentSessionsRevisionRef.current += 1
      setAgentSessions((current) => current.map((item) => (item.id === session.id ? { ...item, ...shown } : item)))
    }
    show(change)
    try {
      await updateAgentSession(session.id, change)
    } catch (requestError: any) {
      if (workspace.generation !== generation || change.title !== undefined) return
      show(replacedBy(change, session))
      onError(requestError?.message || i18next.t('errors.updateSession', { ns: 'agent' }))
    }
  }, [onError, workspace])

  /** Reads the agents installed on this computer; without the list, Kition Agent is the only choice. */
  const loadAgents = useCallback(() => {
    void Promise.resolve()
      .then(listAgents)
      .then((response) => setAgents(response?.items?.length ? response.items : [KITION_AGENT]))
      .catch(() => undefined)
  }, [])

  const openAgentSession = useCallback(async (session: AgentSession) => {
    if (viewOf(session.id)) return
    try {
      await syncSessionEvents(session.id)
    } catch (requestError: any) {
      onError(requestError?.message || i18next.t('errors.loadMessages', { ns: 'agent' }))
    }
  }, [onError, syncSessionEvents, viewOf])

  /**
   * Creates a chat that starts with its documents (`documentPaths`, or a branch's `documentContext`) and, for a
   * branch, the conversation it came from (`history`). A workspace left while the runtime created it keeps what the
   * chat starts with, on this computer, and the one shown now is not touched: the answer is then `null`, as for a
   * refusal.
   */
  const createNewAgentChat = useCallback(async (options?: AgentChatDocuments & {
    focusTab?: boolean
    agent?: AgentId
    history?: AgentChatHistory
  }) => {
    onError('')
    onFeedback('')
    const generation = workspace.generation
    const root = workspace.root

    try {
      // Kition Agent is the runtime's default, so only another agent is named.
      const agent = options?.agent ?? newChatAgent(defaultAgent, agents)
      const session = await createAgentSession(agent === 'kition' ? {} : { agent })
      // Made for the workspace before a switch: it is that workspace's chat, not this one's.
      if (workspace.generation !== generation) {
        keepDocumentContextsFor(root, session.id, options)
        if (options?.history) writeAgentChatHistoryForSession(root, session.id, options.history)
        return null
      }
      agentSessionsRevisionRef.current += 1
      setAgentSessions((current) => [session, ...current.filter((item) => item.id !== session.id)])
      commitSessionView(session.id, emptyAgentSessionView())
      startDocumentContexts(session.id, initialDocumentContext(options))
      if (options?.history) storeChatHistory(session.id, options.history)
      if (options?.focusTab) {
        setPendingFocusedSessionId(session.id)
      }
      return session
    } catch (requestError: any) {
      if (workspace.generation !== generation) return null
      onError(requestError?.message || i18next.t('errors.createSession', { ns: 'agent' }))
      return null
    }
  }, [
    agents, commitSessionView, defaultAgent, initialDocumentContext, keepDocumentContextsFor, onError, onFeedback,
    startDocumentContexts, storeChatHistory, workspace,
  ])

  /** Marks a terminal session as in use once the person types into it. */
  const markTerminalUsed = useCallback((sessionId: number) => {
    setUsedTerminals((current) => {
      if (current.has(sessionId)) return current
      const next = new Set(current).add(sessionId)
      writeUsedTerminals(next)
      return next
    })
  }, [])

  /**
   * Whether a session's agent is fixed: it has a turn, is running one, or is
   * a terminal the person typed into. Another agent then needs a new chat,
   * since the conversation lives with the agent it started with.
   */
  const isAgentLocked = useCallback((sessionId: number) =>
    Boolean(agentSessionViews[sessionId]?.turns.length)
      || agentBusySessions.has(sessionId)
      || usedTerminals.has(sessionId),
  [agentBusySessions, agentSessionViews, usedTerminals])

  /** Another workspace: no session of the last one stays, and late answers about them are dropped. */
  const resetChats = useCallback((root: string) => {
    agentSessionsRevisionRef.current += 1
    setAgentSessions([])
    agentChatHistoriesRef.current = readAgentChatHistoriesForWorkspace(root)
    setAgentChatHistories(agentChatHistoriesRef.current)
    setPendingFocusedSessionId(null)
  }, [])

  /** A deleted chat leaves the list and its history leaves this window (`forgetAgentChat` forgets the stored one). */
  const forgetChat = useCallback((sessionId: number) => {
    agentSessionsRevisionRef.current += 1
    setAgentSessions((current) => current.filter((item) => item.id !== sessionId))
    agentChatHistoriesRef.current = withoutSession(agentChatHistoriesRef.current, sessionId)
    setAgentChatHistories(agentChatHistoriesRef.current)
  }, [])

  return {
    agents,
    agentSessions,
    agentModelOptions,
    resolvedAgentModelKey,
    selectedAgentModel,
    agentChatHistories,
    chatHistoryOf,
    storeChatHistory,
    pendingFocusedSessionId,
    setPendingFocusedSessionId,
    rememberDefaultAgent,
    handleAgentModelChange,
    refreshAgentSessions,
    updateAgentChat,
    loadAgents,
    openAgentSession,
    createNewAgentChat,
    markTerminalUsed,
    isAgentLocked,
    resetChats,
    forgetChat,
  }
}
