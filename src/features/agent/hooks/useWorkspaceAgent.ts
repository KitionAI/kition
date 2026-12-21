import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { getAgentKitEditMode } from '@/features/agent/lib/agentKitEditMode'
import i18next from 'i18next'
import type {
  AgentId,
  AgentStatus,
  AgentExecutionMode,
  AgentLocalSource,
  AgentSession,
  AgentShellApprovalDecision,
  AgentShellApprovalRequest,
  AgentShellApprovalResponse,
  AgentPaneContext,
  AgentTaskMode,
} from '@/api/agent'
import {
  answerAgentApproval,
  cancelAgentTurn,
  createAgentSession,
  deleteAgentSession,
  listAgents,
  listAgentSessionEvents,
  listAgentSessions,
  streamAgentMessage,
} from '@/api/agent'
import { AgentStreamInterruptedError, type AgentStreamNotification } from '@/api/agentStream'
import {
  applySessionEvent,
  applyStatus,
  emptyAgentSessionView,
  markInterrupted,
  SESSION_EVENTS_PAGE,
  type AgentSessionView,
  type AgentTurnView,
} from '@/features/agent/lib/agentSessionView'
import { stepAgentSession, type AgentEffect } from '@/features/agent/lib/agentEventEffects'
import { agentTurnKeptVersions } from '@/features/agent/lib/agentTurnVersions'
import type { AgentSendFailure } from '@/features/agent/lib/agentTurnError'
import { getCurrentLocale, getLanguageNameForLocale } from '@/i18n'
import {
  buildAgentDocumentMentionPromptContext,
  buildExternalAgentPromptContext,
  extractAgentDocumentMentionTokens,
  flattenMentionableWorkspaceDocuments,
  isBinaryAttachmentMention,
  resolveAgentTurnDocuments,
  resolveAgentMentionDocumentPath,
  type AgentMentionableDocument,
} from '@/features/agent/lib/documentMentions'
import { resolveAgentDocumentTarget } from '@/features/agent/lib/agentDocumentTargeting'
import { inferWorkspaceItemFormat } from '@/services/workspaceFormats'
import { recordAgentTaskDone } from '@/services/desktopState'
import { noteProactiveMoment, useProactiveBusy } from '@/features/proactive/public'
import {
  agentDocumentContextOf,
  attachAgentDocumentContext,
  detachAgentDocumentContext,
  releaseClosedAgentDocumentDismissals,
  isAgentDocumentDismissed,
  readAgentDocumentContextsForWorkspace,
  resolveAgentDocumentContextPath,
  resolveAgentDocumentContextPaths,
  writeAgentDocumentContextsForSession,
  type AgentDocumentContext,
} from '@/features/agent/lib/agentDocumentContexts'
import {
  readAgentLocalSourcesForWorkspace,
  writeAgentLocalSourcesForSession,
} from '@/features/agent/lib/agentLocalSources'
import {
  buildAgentModelOptions,
  resolveAgentModelKey,
} from '@/features/agent/lib/agentConfig'
import {
  buildAgentDocumentEditingPromptContext,
  prepareAgentDocumentForTurn,
} from '@/features/agent/lib/agentDocumentEditing'
import { ensurePortalAccountSessionRestored } from '@/services/portalAccount'
import {
  isDesktopRuntime,
  listWorkspaceDocuments,
  type WorkspaceDocumentFormat,
  type WorkspaceDocumentTreeItem,
} from '@/services/desktop'
import { saveDesktopSettings } from '@/services/desktopSettings'
import { notifyFromAgentEvent } from '@/services/desktopNotifications'
import type { DesktopSettingsState } from '@/types/desktopSettings'
import { isWebPreviewMode } from '@/lib/runtimeMode'
import { buildAgentShellApprovalFollowup } from '@/features/agent/lib/agentShellApproval'
import { retryWhileSessionBusy } from '@/features/agent/lib/agentSendRetry'
import { newChatAgent, readUsedTerminals, writeUsedTerminals } from '@/features/agent/lib/agentDefault'
import { readAgentDraftsForWorkspace, writeAgentDraftForSession } from '@/features/agent/lib/agentComposerStore'
import { forgetAgentChat } from '@/features/agent/lib/agentChatDelete'
import { agentChatTitle, pinnedAgentChatIds, readAgentChatIndexForWorkspace } from '@/features/agent/lib/agentChatIndex'
import {
  agentChatPromptContext,
  agentTranscriptUpTo,
  readAgentChatHistoriesForWorkspace,
  replaceAgentTurns,
  writeAgentChatHistoryForSession,
  type AgentChatHistory,
} from '@/features/agent/lib/agentChatHistory'
import { agentPastedText, composeAgentMessage, type AgentPastedText } from '@/features/agent/lib/agentComposerInput'
import {
  editQueuedAgentMessage,
  enqueueAgentMessage,
  removeQueuedAgentMessage,
  type AgentQueuedMessage,
} from '@/features/agent/lib/agentMessageQueue'

type WorkspaceAgentTurnContext = {
  activeDocumentPath?: string
  activeDocumentFormat?: WorkspaceDocumentFormat
  taskMode?: AgentTaskMode
  /** Active workbench tab type. Forwarded to streamAgentMessage so the
   *  backend can swap pane-specific instructions in the system prompt
   *  (e.g. don't suggest document_write when the pane is an image
   *  gallery). Defaults to "document" upstream when omitted. */
  paneContext?: AgentPaneContext
}

/**
 * What a turn is about, taken once: when Send is pressed, a message is queued, or before the folder picker
 * opens. `activeDocumentPath` is the open document then; `documentContextPaths` are the chat's documents then.
 */
type AgentTurnSnapshot = {
  context: WorkspaceAgentTurnContext | undefined
  activeDocumentPath: string
  documentContextPaths: string[]
}

/** A queued message keeps what it is about from when it was queued. */
type QueuedMessage = AgentQueuedMessage<AgentTurnSnapshot>

type UseWorkspaceAgentOptions = {
  settings: DesktopSettingsState
  rootPath: string
  workspaceTreeItems?: WorkspaceDocumentTreeItem[]
  onError: (message: string) => void
  onFeedback: (message: string) => void
  ensureHostedAccountReady?: () => Promise<boolean>
  onSettingsSaved?: (settings: DesktopSettingsState) => void
  onWorkspaceArtifactsSaved?: (sessionId: number) => Promise<void>
  onWorkspaceDocumentsModified?: (paths: string[], sessionId: number) => void | Promise<void>
  prepareActiveDocument?: () => Promise<boolean>
  silentInitialSessionLoad?: boolean
  getTurnContext?: () =>
    | WorkspaceAgentTurnContext
    | null
    | undefined
    | Promise<WorkspaceAgentTurnContext | null | undefined>
}

/** Kition Agent, listed before the runtime reports the installed agents. */
const KITION_AGENT: AgentStatus = { id: 'kition', name: 'Kition Agent', kind: 'builtin', installed: true }

/** Why a chat's turn was stopped when the chat was deleted: its send ends without holding the queue or failing. */
const CHAT_DELETED = new DOMException('The chat was deleted', 'AbortError')

/** Agents that run in their own terminal, known before the runtime lists them. */
const TERMINAL_AGENTS: AgentId[] = ['claude', 'codex-terminal']

/** Whether the agent runs in its own terminal rather than the chat. */
export function isTerminalAgent(id: AgentId, agents: AgentStatus[] = []) {
  const listed = agents.find((agent) => agent.id === id)
  return listed ? listed.kind === 'terminal' : TERMINAL_AGENTS.includes(id)
}

/** The agent answering a session; sessions from before agents answer with Kition Agent. */
export function sessionAgentId(session: Pick<AgentSession, 'agent'> | null | undefined): AgentId {
  return session?.agent || 'kition'
}

/** The desktop notification a live session event raises. */
function notificationOf(notification: AgentStreamNotification) {
  if (notification.method !== 'session.event') return null
  const { event } = notification.params
  const t = (key: string) => i18next.t(key, { ns: 'agent' })
  if (event.type === 'approval/asked') {
    return { event_type: 'user.input_needed', label: event.reason || '' }
  }
  if (event.type !== 'turn/end') return null
  if (event.reason === 'completed') return { event_type: 'task.completed', label: t('timeline.event.taskCompleted') }
  if (event.reason === 'failed' || event.reason === 'step-limit') {
    return { event_type: 'task.failed', label: event.error || t('timeline.event.taskFailed') }
  }
  return null
}

/** Whether a session event ends a turn without an error. */
function turnEnd(notification: AgentStreamNotification) {
  return notification.method === 'session.event' && notification.params.event.type === 'turn/end'
}

/**
 * Tells the proactive surfaces that a turn of this session ended: `keptVersions` when it ended
 * cleanly and Version history can put back every change it made (read from the turn's own tool
 * runs, so each session and turn answers for itself). The versions are read in the turn's
 * workspace (`expectedRoot`), and the answer is dropped when the workspace switched meanwhile
 * (`current`).
 */
function noteTurnEnded(clean: boolean, turn: AgentTurnView | undefined, workspace: { expectedRoot: string; current: () => boolean }) {
  if (!clean || !turn) {
    noteProactiveMoment({ type: 'agentTurnEnded', clean, keptVersions: false })
    return
  }
  const options = workspace.expectedRoot ? { expectedRoot: workspace.expectedRoot } : {}
  void agentTurnKeptVersions(turn, options).catch(() => false).then((keptVersions) => {
    if (workspace.current()) noteProactiveMoment({ type: 'agentTurnEnded', clean, keptVersions })
  })
}

function cleanTurnEnd(notification: AgentStreamNotification) {
  return notification.method === 'session.event' && notification.params.event.type === 'turn/end' && notification.params.event.reason === 'completed'
}

export function useWorkspaceAgent({
  settings,
  rootPath,
  workspaceTreeItems,
  onError,
  onFeedback,
  ensureHostedAccountReady,
  onSettingsSaved,
  onWorkspaceArtifactsSaved,
  onWorkspaceDocumentsModified,
  prepareActiveDocument,
  silentInitialSessionLoad = !isDesktopRuntime(),
  getTurnContext,
}: UseWorkspaceAgentOptions) {
  const [agentSessions, setAgentSessions] = useState<AgentSession[]>([])
  const agentSessionsRevisionRef = useRef(0)
  // Each session's view, reduced from its session events and live stream.
  // The ref is the source of truth so notifications reduce in arrival order
  // outside React's updaters; state mirrors it for rendering.
  const [agentSessionViews, setAgentSessionViews] = useState<Record<number, AgentSessionView>>({})
  const agentSessionViewsRef = useRef<Record<number, AgentSessionView>>({})
  const agentSessionSyncs = useRef<Map<number, Promise<void>>>(new Map())
  // Sessions whose last log read failed: their view may lack turns, so they never count as empty.
  const agentSessionReadFailures = useRef<Set<number>>(new Set())
  // The text a visible send shows until its `user/message` arrives.
  const [agentPendingUserText, setAgentPendingUserText] = useState<Record<number, string>>({})
  const [agentDrafts, setAgentDrafts] = useState<Record<number, string>>({})
  // Long texts pasted into each chat's composer, sent after its typed message.
  const [agentPastedTexts, setAgentPastedTexts] = useState<Record<number, AgentPastedText[]>>({})
  // Messages typed while each chat's agent works; one is sent each time a turn ends.
  const [agentQueues, setAgentQueues] = useState<Record<number, QueuedMessage[]>>({})
  // Chats whose queue waits for the person: their last turn was stopped or failed.
  const [agentQueueHeld, setAgentQueueHeld] = useState<Set<number>>(() => new Set())
  // Chats deleted from the history whose Undo has not passed: their queue sends nothing.
  const [agentSuspendedChats, setAgentSuspendedChats] = useState<Set<number>>(() => new Set())
  // The workspace the drafts belong to, read with them so a write never lands in another workspace.
  const agentDraftsRootRef = useRef('')
  // The latest send of each session that failed before its turn ended in the log; the panel shows it as an error card.
  const [agentSendFailures, setAgentSendFailures] = useState<Record<number, AgentSendFailure>>({})
  // The latest message each session sent visibly, as sent, for Retry.
  const agentLastSentRef = useRef<Record<number, string>>({})
  // Each chat's replaced turns and the conversation it was branched from (Edit, Regenerate, Branch).
  const [agentChatHistories, setAgentChatHistories] = useState<Record<number, AgentChatHistory>>({})
  const agentChatHistoriesRef = useRef<Record<number, AgentChatHistory>>({})
  const [agentModifiedDocumentPaths, setAgentModifiedDocumentPaths] = useState<Set<string>>(new Set())
  // Per-session busy set. Was `agentBusySessionId: number | null` until
  // we hit the cross-session silent-skip: a stale id from session A
  // satisfied the "if (agentBusySessionId)" guard in sendAgentMessage,
  // so a click on Send in session B fell through with no POST and no
  // loading/error feedback because the button's `busy` check was
  // per-session and stayed false on B. Tracking busy per-session lets
  // independent chat tabs run concurrently AND keeps the disabled /
  // stop affordance scoped to the session that actually has a stream
  // in flight.
  const [agentBusySessions, setAgentBusySessions] = useState<Set<number>>(() => new Set())
  const [usedTerminals, setUsedTerminals] = useState<Set<number>>(readUsedTerminals)
  // No proactive surface (tips, the star prompt) while an agent runs.
  useProactiveBusy('agent', agentBusySessions.size > 0)
  const markSessionBusy = useCallback((sessionId: number, busy: boolean) => {
    setAgentBusySessions((current) => {
      if (busy ? current.has(sessionId) : !current.has(sessionId)) return current
      const next = new Set(current)
      if (busy) next.add(sessionId)
      else next.delete(sessionId)
      return next
    })
  }, [])
  const [pendingFocusedSessionId, setPendingFocusedSessionId] = useState<number | null>(null)
  const [selectedAgentModelKey, setSelectedAgentModelKey] = useState('')
  const [agents, setAgents] = useState<AgentStatus[]>([KITION_AGENT])
  const [fallbackMentionableDocuments, setFallbackMentionableDocuments] = useState<AgentMentionableDocument[]>([])
  const liveMentionableDocuments = useMemo(
    () => workspaceTreeItems === undefined
      ? []
      : flattenMentionableWorkspaceDocuments(workspaceTreeItems),
    [workspaceTreeItems],
  )
  const mentionableDocuments = workspaceTreeItems === undefined
    ? fallbackMentionableDocuments
    : liveMentionableDocuments
  // The workspace's documents now, so a chat's documents compare their paths as the composer resolves them.
  const mentionableDocumentsRef = useRef(mentionableDocuments)
  mentionableDocumentsRef.current = mentionableDocuments
  const [agentLocalSources, setAgentLocalSources] = useState<Record<number, AgentLocalSource[]>>({})
  const [agentDocumentContexts, setAgentDocumentContexts] = useState<
    Record<number, AgentDocumentContext>
  >({})
  const agentDocumentContextsRef = useRef<Record<number, AgentDocumentContext>>({})
  // The document open in the editor, as `followAgentOpenDocument` last heard it; undefined until then.
  const openDocumentPathRef = useRef<string | undefined>(undefined)
  // One more each time the workspace changes: what an await brings back after a switch belongs to the
  // workspace before it, and is dropped.
  const workspaceGenerationRef = useRef(0)
  // The chats of this workspace being deleted, or deleted: a send of one that waits (the account, the log) ends.
  const agentDeletedChatsRef = useRef<Set<number>>(new Set())
  const agentAbortControllers = useRef<Record<number, AbortController>>({})
  const agentSendInFlightSessions = useRef<Set<number>>(new Set())
  // The delayed log read after Stop, per session; cleared when the session
  // or the workspace goes away.
  const agentResyncTimers = useRef<Map<number, number>>(new Map())
  const clearResyncTimers = useCallback((sessionId?: number) => {
    for (const [id, timer] of agentResyncTimers.current) {
      if (sessionId !== undefined && id !== sessionId) continue
      window.clearTimeout(timer)
      agentResyncTimers.current.delete(id)
    }
  }, [])
  useEffect(() => () => clearResyncTimers(), [clearResyncTimers])

  const commitSessionView = useCallback((sessionId: number, view: AgentSessionView) => {
    if (agentSessionViewsRef.current[sessionId] === view) return
    agentSessionViewsRef.current = { ...agentSessionViewsRef.current, [sessionId]: view }
    setAgentSessionViews(agentSessionViewsRef.current)
  }, [])

  const dropSessionView = useCallback((sessionId: number) => {
    if (!(sessionId in agentSessionViewsRef.current)) return
    const next = { ...agentSessionViewsRef.current }
    delete next[sessionId]
    agentSessionViewsRef.current = next
    setAgentSessionViews(next)
  }, [])

  const setSendFailure = useCallback((sessionId: number, failure: AgentSendFailure | null) => {
    setAgentSendFailures((current) => {
      if (!failure && !(sessionId in current)) return current
      const next = { ...current }
      if (failure) next[sessionId] = failure
      else delete next[sessionId]
      return next
    })
  }, [])

  const setPendingUserText = useCallback((sessionId: number, text: string) => {
    setAgentPendingUserText((current) => {
      if ((current[sessionId] || '') === text) return current
      const next = { ...current }
      if (text) next[sessionId] = text
      else delete next[sessionId]
      return next
    })
  }, [])

  /**
   * Reads the session log after the view's cursor, page by page, into the
   * view. Synced events fire no effects: they already happened. One read
   * per session runs at a time; a second call joins it.
   */
  const syncSessionEvents = useCallback((sessionId: number) => {
    const running = agentSessionSyncs.current.get(sessionId)
    if (running) return running
    const sync = (async () => {
      try {
        for (;;) {
          const cursor = (agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView()).cursor
          const page = await listAgentSessionEvents(sessionId, cursor)
          const items = page.items || []
          const view = items.reduce(applySessionEvent, agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView())
          commitSessionView(sessionId, view)
          if (items.length < SESSION_EVENTS_PAGE || view.cursor === cursor) break
        }
        agentSessionReadFailures.current.delete(sessionId)
      } catch (error) {
        agentSessionReadFailures.current.add(sessionId)
        throw error
      }
    })().finally(() => agentSessionSyncs.current.delete(sessionId))
    agentSessionSyncs.current.set(sessionId, sync)
    return sync
  }, [commitSessionView])

  const agentModelOptions = useMemo(() => buildAgentModelOptions(settings), [settings])
  const resolvedAgentModelKey = useMemo(
    () => resolveAgentModelKey(settings, agentModelOptions, selectedAgentModelKey),
    [agentModelOptions, selectedAgentModelKey, settings],
  )
  const selectedAgentModel = agentModelOptions.find((option) => option.key === resolvedAgentModelKey) || null

  /** Sets a chat's draft and keeps it on this computer, so it is there when the chat comes back. */
  const storeAgentDraft = useCallback((sessionId: number, value: string) => {
    setAgentDrafts((current) => (current[sessionId] || '') === value ? current : { ...current, [sessionId]: value })
    writeAgentDraftForSession(agentDraftsRootRef.current, sessionId, value)
  }, [])

  const setAgentDraft = storeAgentDraft

  /** Sets a chat's history and keeps it on this computer; `undefined` forgets it. */
  const storeChatHistory = useCallback((sessionId: number, history: AgentChatHistory | undefined) => {
    const next = { ...agentChatHistoriesRef.current }
    if (history) next[sessionId] = history
    else delete next[sessionId]
    agentChatHistoriesRef.current = next
    setAgentChatHistories(next)
    writeAgentChatHistoryForSession(agentDraftsRootRef.current, sessionId, history)
  }, [])

  const setQueueHeld = useCallback((sessionId: number, held: boolean) => {
    setAgentQueueHeld((current) => {
      if (held === current.has(sessionId)) return current
      const next = new Set(current)
      if (held) next.add(sessionId)
      else next.delete(sessionId)
      return next
    })
  }, [])

  /** What a turn of `sessionId` is about now: the open document and the chat's documents. */
  const takeAgentTurn = useCallback(async (sessionId: number): Promise<AgentTurnSnapshot> => {
    const context = (await getTurnContext?.()) || undefined
    const activeDocumentPath = resolveAgentMentionDocumentPath(
      mentionableDocumentsRef.current,
      String(context?.activeDocumentPath || ''),
    )
    const documentContextPaths = resolveAgentDocumentContextPaths(
      agentDocumentContextsRef.current,
      sessionId,
      activeDocumentPath,
      mentionableDocumentsRef.current,
    )
    return { context, activeDocumentPath, documentContextPaths }
  }, [getTurnContext])

  /** Holds a chat's queued messages while its delete waits for Undo (`true`), and lets them go again (`false`). */
  const suspendAgentChat = useCallback((sessionId: number, suspended: boolean) => {
    setAgentSuspendedChats((current) => {
      if (suspended === current.has(sessionId)) return current
      const next = new Set(current)
      if (suspended) next.add(sessionId)
      else next.delete(sessionId)
      return next
    })
  }, [])

  const updateAgentQueue = useCallback((sessionId: number, change: (queue: QueuedMessage[]) => QueuedMessage[]) => {
    setAgentQueues((current) => {
      const next = change(current[sessionId] || [])
      const queues = { ...current }
      if (next.length) queues[sessionId] = next
      else delete queues[sessionId]
      return queues
    })
  }, [])

  const removePastedTexts = useCallback((sessionId: number) => {
    setAgentPastedTexts((current) => {
      if (!(sessionId in current)) return current
      const next = { ...current }
      delete next[sessionId]
      return next
    })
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
    const generation = workspaceGenerationRef.current
    void takeAgentTurn(sessionId).catch(() => undefined).then((turn) => {
      if (workspaceGenerationRef.current !== generation) return
      updateAgentQueue(sessionId, (queue) => enqueueAgentMessage(queue, text, { ...options, turn }))
    })
  }, [agentDrafts, agentPastedTexts, removePastedTexts, storeAgentDraft, takeAgentTurn, updateAgentQueue])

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
      const next = { ...current }
      if (remaining.length) next[sessionId] = remaining
      else delete next[sessionId]
      return next
    })
  }, [])

  const storeAgentDocumentContext = useCallback((sessionId: number, context: AgentDocumentContext) => {
    const next = { ...agentDocumentContextsRef.current, [sessionId]: context }
    agentDocumentContextsRef.current = next
    setAgentDocumentContexts(next)
    writeAgentDocumentContextsForSession(rootPath, sessionId, context)
  }, [rootPath])

  /** Adds a document to the chat on purpose: it stays whatever document is open. */
  const addAgentDocumentContext = useCallback((sessionId: number, path: string) => {
    const normalizedPath = String(path || '').trim()
    if (!normalizedPath) {
      return
    }
    storeAgentDocumentContext(
      sessionId,
      attachAgentDocumentContext(
        agentDocumentContextsRef.current[sessionId],
        normalizedPath,
        mentionableDocumentsRef.current,
      ),
    )
  }, [storeAgentDocumentContext])

  /**
   * Takes a document out of the chat. `activePath` is the document open in the editor: taken out, it does not
   * come back by itself while it is open (when it is not given, `path` is taken to be the open document).
   */
  const removeAgentDocumentContext = useCallback((sessionId: number, path: string, activePath?: string) => {
    const normalizedPath = String(path || '').trim()
    if (!normalizedPath) {
      return
    }
    storeAgentDocumentContext(
      sessionId,
      detachAgentDocumentContext(
        agentDocumentContextsRef.current[sessionId],
        normalizedPath,
        activePath,
        mentionableDocumentsRef.current,
      ),
    )
  }, [storeAgentDocumentContext])

  /**
   * The document open in the editor is now `activePath`: a document taken out of a chat while it was open
   * stays out only while it is open, so reopening it brings it back to the chat.
   */
  const followAgentOpenDocument = useCallback((activePath: string) => {
    openDocumentPathRef.current = activePath
    for (const [sessionId, context] of Object.entries(agentDocumentContextsRef.current)) {
      const next = releaseClosedAgentDocumentDismissals(context, activePath, mentionableDocumentsRef.current)
      if (next !== context) storeAgentDocumentContext(Number(sessionId), next)
    }
  }, [storeAgentDocumentContext])

  const resolveAgentDocumentContext = useCallback((sessionId: number, automaticPath: string) => (
    resolveAgentDocumentContextPath(agentDocumentContexts, sessionId, automaticPath, mentionableDocuments)
  ), [agentDocumentContexts, mentionableDocuments])

  const resolveAgentDocumentContexts = useCallback((sessionId: number, automaticPath: string) => (
    resolveAgentDocumentContextPaths(agentDocumentContexts, sessionId, automaticPath, mentionableDocuments)
  ), [agentDocumentContexts, mentionableDocuments])

  const addAgentLocalSource = useCallback((sessionId: number, source: AgentLocalSource) => {
    setAgentLocalSources((current) => {
      const existing = current[sessionId] || []
      if (existing.some((item) => item.root_path === source.root_path)) {
        return current
      }
      const nextSources = [...existing, source].slice(0, 8)
      writeAgentLocalSourcesForSession(rootPath, sessionId, nextSources)
      return { ...current, [sessionId]: nextSources }
    })
  }, [rootPath])

  const removeAgentLocalSource = useCallback((sessionId: number, sourceId: string) => {
    setAgentLocalSources((current) => {
      const nextSources = (current[sessionId] || []).filter((item) => item.id !== sourceId)
      if (nextSources.length === (current[sessionId] || []).length) {
        return current
      }
      if (nextSources.length) {
        writeAgentLocalSourcesForSession(rootPath, sessionId, nextSources)
        return { ...current, [sessionId]: nextSources }
      }
      writeAgentLocalSourcesForSession(rootPath, sessionId, [])
      const next = { ...current }
      delete next[sessionId]
      return next
    })
  }, [rootPath])

  const refreshMentionableDocuments = useCallback(async () => {
    try {
      const response = await listWorkspaceDocuments()
      setFallbackMentionableDocuments(flattenMentionableWorkspaceDocuments(response.items || []))
    } catch {
      setFallbackMentionableDocuments([])
    }
  }, [])

  const clearModifiedDocumentPath = useCallback((path: string) => {
    if (!path) {
      return
    }

    setAgentModifiedDocumentPaths((current) => {
      if (!current.has(path)) {
        return current
      }
      const next = new Set(current)
      next.delete(path)
      return next
    })
  }, [])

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
      // The chats pinned in the history are listed however old they are.
      const response = await listAgentSessions(pinnedAgentChatIds(agentDraftsRootRef.current))
      if (agentSessionsRevisionRef.current !== revisionAtStart) {
        return
      }
      const sessions = response.items || []
      setAgentSessions(sessions)
      if (preferredSessionId) {
        setPendingFocusedSessionId(preferredSessionId)
      }
    } catch (requestError: any) {
      if (!options.silent) {
        onError(requestError?.message || i18next.t('errors.loadSessions', { ns: 'agent' }))
      }
    }
  }, [onError])

  // Reset every per-session cache when the workspace root changes so the
  // right-side chat tab bar (and downstream state) tracks the active
  // workspace. Backend listSessions already filters by workspace_root, but
  // WorkspaceScreen doesn't remount on workspace switch — without this reset
  // the previous workspace's sessions/messages/streams stay in React state
  // until the user manually closes them. Initial mount also goes through
  // here, so we drop the redundant mount-time refresh from the caller.
  const lastLoadedRootPathRef = useRef<string | null>(null)
  useEffect(() => {
    const nextRoot = rootPath || ''
    if (lastLoadedRootPathRef.current === nextRoot) {
      return
    }
    lastLoadedRootPathRef.current = nextRoot
    agentSessionsRevisionRef.current += 1
    workspaceGenerationRef.current += 1

    for (const controller of Object.values(agentAbortControllers.current)) {
      controller?.abort()
    }
    agentAbortControllers.current = {}
    agentSendInFlightSessions.current.clear()
    agentDeletedChatsRef.current = new Set()
    clearResyncTimers()

    setAgentSessions([])
    agentSessionViewsRef.current = {}
    agentSessionSyncs.current.clear()
    agentSessionReadFailures.current.clear()
    setAgentSessionViews({})
    setAgentPendingUserText({})
    setAgentSendFailures({})
    agentLastSentRef.current = {}
    agentDraftsRootRef.current = nextRoot
    setAgentDrafts(readAgentDraftsForWorkspace(nextRoot))
    agentChatHistoriesRef.current = readAgentChatHistoriesForWorkspace(nextRoot)
    setAgentChatHistories(agentChatHistoriesRef.current)
    setAgentPastedTexts({})
    setAgentQueues({})
    setAgentQueueHeld(new Set())
    setAgentSuspendedChats(new Set())
    setAgentModifiedDocumentPaths(new Set())
    setAgentBusySessions(new Set())
    setPendingFocusedSessionId(null)
    setFallbackMentionableDocuments([])
    setAgentLocalSources(readAgentLocalSourcesForWorkspace(nextRoot))
    const nextDocumentContexts = readAgentDocumentContextsForWorkspace(nextRoot)
    agentDocumentContextsRef.current = nextDocumentContexts
    setAgentDocumentContexts(nextDocumentContexts)

    if (!nextRoot || isWebPreviewMode()) {
      return
    }
    void refreshAgentSessions(undefined, { silent: silentInitialSessionLoad })
    // Without the list, Kition Agent is the only choice.
    void Promise.resolve()
      .then(listAgents)
      .then((response) => setAgents(response?.items?.length ? response.items : [KITION_AGENT]))
      .catch(() => undefined)
    if (workspaceTreeItems === undefined) {
      void refreshMentionableDocuments()
    }
  }, [clearResyncTimers, refreshAgentSessions, refreshMentionableDocuments, rootPath, silentInitialSessionLoad, workspaceTreeItems])

  const openAgentSession = useCallback(async (session: AgentSession) => {
    if (agentSessionViewsRef.current[session.id]) return
    try {
      await syncSessionEvents(session.id)
    } catch (requestError: any) {
      onError(requestError?.message || i18next.t('errors.loadMessages', { ns: 'agent' }))
    }
  }, [onError, syncSessionEvents])

  const createNewAgentChat = useCallback(async (options?: {
    focusTab?: boolean
    /** Documents the chat is about on purpose. */
    documentPaths?: string[]
    /** The documents of the chat it branches from. */
    documentContext?: AgentDocumentContext
    agent?: AgentId
  }) => {
    onError('')
    onFeedback('')
    const generation = workspaceGenerationRef.current

    try {
      // Kition Agent is the runtime's default, so only another agent is named.
      const agent = options?.agent ?? newChatAgent(defaultAgent, agents)
      const session = await createAgentSession(agent === 'kition' ? {} : { agent })
      // Made for the workspace before a switch: it is that workspace's chat, not this one's.
      if (workspaceGenerationRef.current !== generation) return null
      agentSessionsRevisionRef.current += 1
      setAgentSessions((current) => [session, ...current.filter((item) => item.id !== session.id)])
      commitSessionView(session.id, emptyAgentSessionView())
      // A branch's documents as they are now: a dismissal ends when its document is no longer open.
      const initialContext = options?.documentContext && openDocumentPathRef.current !== undefined
        ? releaseClosedAgentDocumentDismissals(
          options.documentContext,
          openDocumentPathRef.current,
          mentionableDocumentsRef.current,
        )
        : options?.documentContext ?? agentDocumentContextOf(options?.documentPaths)
      if (initialContext.attached.length || initialContext.dismissed.length) {
        storeAgentDocumentContext(session.id, initialContext)
      }
      if (options?.focusTab) {
        setPendingFocusedSessionId(session.id)
      }
      return session
    } catch (requestError: any) {
      if (workspaceGenerationRef.current !== generation) return null
      onError(requestError?.message || i18next.t('errors.createSession', { ns: 'agent' }))
      return null
    }
  }, [agents, commitSessionView, defaultAgent, onError, onFeedback, storeAgentDocumentContext])

  /**
   * Deletes a chat in the runtime and forgets what this computer kept of it; false when the runtime refused. A
   * workspace left while the runtime deleted keeps the state of the one shown now as it is.
   */
  const deleteAgentChat = useCallback(async (sessionId: number) => {
    const root = agentDraftsRootRef.current
    agentDeletedChatsRef.current.add(sessionId)
    agentAbortControllers.current[sessionId]?.abort(CHAT_DELETED)
    delete agentAbortControllers.current[sessionId]
    clearResyncTimers(sessionId)

    try {
      await deleteAgentSession(sessionId)
    } catch (requestError: any) {
      if (agentDraftsRootRef.current === root) {
        // The runtime kept the chat: its sends go on, and its queue is as it was (a stopped turn does not hold it).
        agentDeletedChatsRef.current.delete(sessionId)
        onError(requestError?.message || i18next.t('errors.deleteSession', { ns: 'agent' }))
      }
      return false
    }
    forgetAgentChat(root, sessionId)
    if (agentDraftsRootRef.current !== root) return true

    agentSessionsRevisionRef.current += 1
    setAgentSessions((current) => current.filter((item) => item.id !== sessionId))
    const dropSession = <T,>(current: Record<number, T>) => {
      if (!(sessionId in current)) {
        return current
      }
      const next = { ...current }
      delete next[sessionId]
      return next
    }
    dropSessionView(sessionId)
    agentSessionReadFailures.current.delete(sessionId)
    setAgentPendingUserText(dropSession)
    setAgentSendFailures(dropSession)
    delete agentLastSentRef.current[sessionId]
    setAgentDrafts(dropSession)
    setAgentPastedTexts(dropSession)
    setAgentQueues(dropSession)
    setQueueHeld(sessionId, false)
    suspendAgentChat(sessionId, false)
    agentChatHistoriesRef.current = dropSession(agentChatHistoriesRef.current)
    setAgentChatHistories(agentChatHistoriesRef.current)
    setAgentLocalSources(dropSession)
    setAgentDocumentContexts((current) => {
      const next = dropSession(current)
      agentDocumentContextsRef.current = next
      return next
    })
    agentSendInFlightSessions.current.delete(sessionId)
    markSessionBusy(sessionId, false)
    return true
  }, [clearResyncTimers, dropSessionView, markSessionBusy, onError, setQueueHeld, suspendAgentChat])

  const markAgentModifiedDocuments = useCallback((paths: string[], sessionId: number) => {
    setAgentModifiedDocumentPaths((current) => {
      const next = new Set(current)
      paths.forEach((path) => next.add(path))
      return next
    })
    void onWorkspaceDocumentsModified?.(paths, sessionId)
  }, [onWorkspaceDocumentsModified])

  const sendAgentMessage = useCallback(async (
    sessionId: number,
    followup?: {
      content?: string
      hideUserMessage?: boolean
      executionMode?: AgentExecutionMode
      localSources?: AgentLocalSource[]
      shellApproval?: AgentShellApprovalResponse
      /** The message replaces earlier turns (Edit, Regenerate): the agent is told which. */
      replacing?: boolean
      /** What the turn is about, when it was taken before (a queued message, a send that asked for a folder). */
      turn?: AgentTurnSnapshot
    },
  ) => {
    // The composer's send carries the typed draft and the texts pasted as chips.
    const fromComposer = followup?.content === undefined
    const typedDraft = agentDrafts[sessionId] ?? ''
    const pastedTexts = fromComposer ? agentPastedTexts[sessionId] ?? [] : []
    const content = fromComposer
      ? composeAgentMessage(typedDraft, pastedTexts)
      : (followup?.content ?? '').trim()
    // Block double-sends for THIS session only — other sessions remain
    // free to run independently. The bare `if (agentBusySessionId)`
    // form was the cross-session silent-skip bug; a click on another
    // session's Send fell through here with no POST and no feedback.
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
    const generation = workspaceGenerationRef.current
    const switched = () => workspaceGenerationRef.current !== generation
    // A delete of the chat during an await ends the send too, with nothing of it kept: no draft back in the
    // composer, no hold on the queue. The chat's state is let go here, as the runtime may refuse the delete.
    const ended = () => {
      if (switched()) return true
      if (!agentDeletedChatsRef.current.has(sessionId)) return false
      agentSendInFlightSessions.current.delete(sessionId)
      setPendingUserText(sessionId, '')
      markSessionBusy(sessionId, false)
      return true
    }
    // The workspace the send's draft belongs to, so a draft put back never lands in another one.
    const draftsRoot = agentDraftsRootRef.current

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
    const {
      context: turnContext,
      activeDocumentPath: automaticActiveDocumentPath,
      documentContextPaths,
    } = turn
    // The open document the person took out of this chat is not saved for the turn.
    const documentPrepared = await prepareAgentDocumentForTurn({
      prepare: isAgentDocumentDismissed(
        agentDocumentContextsRef.current,
        sessionId,
        automaticActiveDocumentPath,
        mentionableDocumentsRef.current,
      )
        ? undefined
        : prepareActiveDocument,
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
      if (fromComposer) {
        setAgentDrafts((current) => {
          if (current[sessionId]?.trim()) return current
          writeAgentDraftForSession(draftsRoot, sessionId, typedDraft)
          return { ...current, [sessionId]: typedDraft }
        })
        if (pastedTexts.length) {
          setAgentPastedTexts((current) => ({ ...current, [sessionId]: [...pastedTexts, ...(current[sessionId] || [])] }))
        }
      }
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
    // Catch up with the log first, so live events continue from its end.
    await syncSessionEvents(sessionId).catch(() => undefined)
    if (ended()) return
    const turnsBefore = agentSessionViewsRef.current[sessionId]?.turns.length ?? 0

    const abortController = new AbortController()
    agentAbortControllers.current[sessionId] = abortController
    let documentsChanged = false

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

    const onNotification = (notification: AgentStreamNotification) => {
      const before = agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView()
      const step = stepAgentSession(before, notification)
      if (step.gap) {
        // Events went missing: read the log, then follow the stream again.
        void syncSessionEvents(sessionId).catch(() => undefined)
        return
      }
      commitSessionView(sessionId, step.view)
      if (notification.method === 'session.event' && notification.params.event.type === 'user/message') {
        setPendingUserText(sessionId, '')
      }
      step.effects.forEach(runEffect)
      const desktopNotification = step.view.cursor > before.cursor ? notificationOf(notification) : null
      if (step.view.cursor > before.cursor && cleanTurnEnd(notification)) void recordAgentTaskDone()
      if (step.view.cursor > before.cursor && turnEnd(notification)) {
        const generation = workspaceGenerationRef.current
        noteTurnEnded(cleanTurnEnd(notification), step.view.turns.at(-1), { expectedRoot: lastLoadedRootPathRef.current ?? '', current: () => workspaceGenerationRef.current === generation })
      }
      if (desktopNotification) void notifyFromAgentEvent(desktopNotification)
    }

    try {
      const draftMentionTokens = extractAgentDocumentMentionTokens(content)
      const mentionTokens = Array.from(new Set([
        ...draftMentionTokens,
        ...documentContextPaths,
      ]))
      let availableMentionableDocuments = mentionableDocuments
      if (mentionTokens.length && !availableMentionableDocuments.length) {
        try {
          const response = await listWorkspaceDocuments()
          availableMentionableDocuments = flattenMentionableWorkspaceDocuments(response.items || [])
          setFallbackMentionableDocuments(availableMentionableDocuments)
        } catch {
          availableMentionableDocuments = []
        }
        if (ended()) return
      }
      const documentsByPath = new Map(
        availableMentionableDocuments.map((document) => [document.path, document]),
      )
      const activeDocumentPath = documentContextPaths.find((path) => (
        path === automaticActiveDocumentPath || documentsByPath.get(path)?.kind !== 'folder'
      )) || ''
      const contextReferencePaths = documentContextPaths.filter(
        (path) => path !== activeDocumentPath,
      )
      const activeDocumentFormat = activeDocumentPath === automaticActiveDocumentPath
        ? turnContext?.activeDocumentFormat
        : documentsByPath.get(activeDocumentPath)?.format
      // The chat's documents by their exact paths; only what the message mentions is matched as typed.
      const mentionResolution = resolveAgentTurnDocuments({
        content,
        paths: contextReferencePaths,
        documents: availableMentionableDocuments,
      })
      // An agent on this computer gets Kition's rules with its session; each turn says which
      // documents and which of Kition's tools.
      const documentPromptContext = external ? buildExternalAgentPromptContext({
        activeDocumentPath,
        activeDocumentFormat,
        referencedDocuments: mentionResolution.resolved,
        unresolvedTokens: mentionResolution.unresolved,
      }) : [
        buildAgentDocumentMentionPromptContext({
          activeDocumentPath,
          activeDocumentFormat,
          referencedDocuments: mentionResolution.resolved,
          unresolvedTokens: mentionResolution.unresolved,
        }),
        buildAgentDocumentEditingPromptContext({
          activeDocumentPath,
          activeDocumentFormat,
        }),
      ].filter(Boolean).join('\n\n')
      // A branched chat carries the conversation it came from; a replacing message says what it replaced.
      const promptContext = [
        agentChatPromptContext({
          view: agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView(),
          history: agentChatHistoriesRef.current[sessionId],
          external,
          replacing: followup?.replacing === true,
        }),
        documentPromptContext,
      ].filter(Boolean).join('\n\n')
      const attachmentPaths = Array.from(new Set([
        ...(isBinaryAttachmentMention(activeDocumentFormat, activeDocumentPath)
          ? [activeDocumentPath]
          : []),
        ...mentionResolution.resolved
          .filter(
            (document) => document.kind !== 'folder'
              && isBinaryAttachmentMention(document.format, document.path),
          )
          .map((document) => document.path),
      // An agent on this computer reads documents through Kition's tools; only images go with it.
      ].filter((path) => !external || inferWorkspaceItemFormat(path) === 'image')))
      const { requestActiveDocumentPath, saveMarkdown } =
        resolveAgentDocumentTarget({
          currentDocumentPath: activeDocumentPath,
          referencedDocuments: mentionResolution.resolved,
          bindDocumentContext: Boolean(activeDocumentPath),
          allowSaveMarkdown: true,
        })

      await retryWhileSessionBusy(() => streamAgentMessage({
        sessionId,
        content,
        promptContext,
        attachmentPaths,
        localSources: followup?.localSources ?? agentLocalSources[sessionId] ?? [],
        activeDocumentPath: requestActiveDocumentPath,
        paneContext: turnContext?.paneContext,
        taskMode: turnContext?.taskMode,
        executionMode: followup?.executionMode,
        kitEditMode: getAgentKitEditMode(),
        shellApproval: followup?.shellApproval,
        hideUserMessage: followup?.hideUserMessage === true,
        modelId: external ? '' : selectedAgentModel?.key,
        runtimeModel,
        saveMarkdown,
        language: getLanguageNameForLocale(getCurrentLocale()),
        signal: abortController.signal,
        onNotification,
      }), { signal: abortController.signal })

      if (documentsChanged) {
        await refreshMentionableDocuments()
      }
      void refreshAgentSessions(undefined, { silent: true })
      setPendingFocusedSessionId(sessionId)
      const delivered = agentSessionViewsRef.current[sessionId]?.turns.at(-1)?.deliverables.at(-1)
      if (delivered) onFeedback(`Agent saved an artifact: ${delivered.path}`)
    } catch (requestError: any) {
      if (switched()) return
      const canceled = requestError?.name === 'AbortError'
      const interrupted = requestError instanceof AgentStreamInterruptedError
      const view = agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView()
      commitSessionView(sessionId, canceled || interrupted
        ? markInterrupted(view)
        : applyStatus(view, 'idle'))
      // The turn this send opened, when the log has it and it has not ended.
      const openedTurn = view.turns.length > turnsBefore && !view.turns.at(-1)?.end ? view.turns.at(-1)!.turn : null
      // A turn its chat's delete stopped shows no error and leaves the queue as it was: the runtime may refuse the delete.
      if (abortController.signal.reason === CHAT_DELETED) return
      // The queue waits for the person after a stopped, interrupted or failed turn.
      setQueueHeld(sessionId, true)
      if (canceled) {
        // The runtime logs the stopped turn a moment after the stream closes.
        clearResyncTimers(sessionId)
        agentResyncTimers.current.set(sessionId, window.setTimeout(() => {
          agentResyncTimers.current.delete(sessionId)
          void syncSessionEvents(sessionId).catch(() => undefined)
        }, 1000))
      } else if (interrupted) {
        // An open turn is marked interrupted and its card offers Continue; a send without a turn gets a card here.
        if (openedTurn === null) failSend(requestError.message, { interrupted: true, cause: 'network' })
      } else {
        failSend(requestError?.message || i18next.t('timeline.event.taskFailed', { ns: 'agent' }), { turn: openedTurn })
      }
    } finally {
      if (!switched()) {
        delete agentAbortControllers.current[sessionId]
        setPendingUserText(sessionId, '')
        await syncSessionEvents(sessionId).catch(() => undefined)
        agentSendInFlightSessions.current.delete(sessionId)
        markSessionBusy(sessionId, false)
      }
    }
  }, [
    agentBusySessions,
    agentDrafts,
    agentPastedTexts,
    agentSessions,
    clearResyncTimers,
    commitSessionView,
    ensureHostedAccountReady,
    takeAgentTurn,
    mentionableDocuments,
    agentLocalSources,
    markAgentModifiedDocuments,
    onError,
    onFeedback,
    onWorkspaceArtifactsSaved,
    prepareActiveDocument,
    refreshAgentSessions,
    refreshMentionableDocuments,
    selectedAgentModel,
    setPendingUserText,
    setSendFailure,
    syncSessionEvents,
    markSessionBusy,
    removePastedTexts,
    setQueueHeld,
    storeAgentDraft,
  ])

  // Each time a chat's turn ends, its queue sends the next message, unless it is held or its chat is being deleted.
  useEffect(() => {
    for (const [key, queue] of Object.entries(agentQueues)) {
      const sessionId = Number(key)
      const next = queue[0]
      if (
        !next
        || agentQueueHeld.has(sessionId)
        || agentSuspendedChats.has(sessionId)
        || agentBusySessions.has(sessionId)
        || agentSendInFlightSessions.current.has(sessionId)
      ) continue
      updateAgentQueue(sessionId, (current) => removeQueuedAgentMessage(current, next.id))
      void sendAgentMessage(sessionId, { content: next.text, turn: next.turn })
    }
  }, [agentBusySessions, agentQueueHeld, agentQueues, agentSuspendedChats, sendAgentMessage, updateAgentQueue])

  /** Sends a queued message now, while its chat's agent is not working, and lets the rest of the queue follow. */
  const sendQueuedAgentDraft = useCallback((sessionId: number, id: string) => {
    const message = agentQueues[sessionId]?.find((item) => item.id === id)
    if (!message || agentBusySessions.has(sessionId)) return
    updateAgentQueue(sessionId, (queue) => removeQueuedAgentMessage(queue, id))
    void sendAgentMessage(sessionId, { content: message.text, turn: message.turn })
  }, [agentBusySessions, agentQueues, sendAgentMessage, updateAgentQueue])

  /** Sends the latest turn's message again, as it was sent (`text`, as logged, when this run did not send it). */
  const retryAgentTurn = useCallback((sessionId: number, text: string) => {
    void sendAgentMessage(sessionId, { content: agentLastSentRef.current[sessionId] || text })
  }, [sendAgentMessage])

  /**
   * Sends `content` in place of turn `turn` and every turn after it: those fold into "Replaced" in the chat, and the
   * agent is told to disregard them. The runtime keeps every turn of a session, so the message is a new turn.
   */
  const replaceAgentTurnsFrom = useCallback((sessionId: number, turn: number, content: string) => {
    const view = agentSessionViewsRef.current[sessionId]
    const last = view?.turns.at(-1)
    if (!view || !last || !content.trim() || agentBusySessions.has(sessionId) || agentSendInFlightSessions.current.has(sessionId)) return
    if (!view.turns.some((each) => each.turn === turn)) return
    storeChatHistory(sessionId, replaceAgentTurns(agentChatHistoriesRef.current[sessionId], turn, last.turn))
    void sendAgentMessage(sessionId, { content, replacing: true })
  }, [agentBusySessions, sendAgentMessage, storeChatHistory])

  /** Regenerate: sends the turn's message again, as Retry does, in place of the turn and those after it. */
  const regenerateAgentTurn = useCallback((sessionId: number, turn: number) => {
    const view = agentSessionViewsRef.current[sessionId]
    const target = view?.turns.find((each) => each.turn === turn)
    if (!target || target.source !== 'user' || !target.userText) return
    // The latest turn goes again as it was sent (with its pasted texts), as Retry sends it.
    const latest = view?.turns.at(-1)?.turn === turn
    replaceAgentTurnsFrom(sessionId, turn, (latest && agentLastSentRef.current[sessionId]) || target.userText)
  }, [replaceAgentTurnsFrom])

  /** Edit and resend: the edited message in place of the turn and those after it. */
  const editAgentMessage = useCallback((sessionId: number, turn: number, content: string) => {
    replaceAgentTurnsFrom(sessionId, turn, content.trim())
  }, [replaceAgentTurnsFrom])

  /**
   * Branch into a new chat from turn `turn`: a new chat with the same agent and documents, carrying the
   * conversation up to that turn. A session cannot be copied, so the conversation goes to the agent as context with
   * the new chat's messages.
   */
  const branchAgentChat = useCallback(async (sessionId: number, turn: number) => {
    const view = agentSessionViewsRef.current[sessionId]
    if (!view) return null
    const source = agentSessions.find((item) => item.id === sessionId)
    const transcript = agentTranscriptUpTo(view, agentChatHistoriesRef.current[sessionId], turn)
    const created = await createNewAgentChat({
      focusTab: true,
      agent: sessionAgentId(source),
      documentContext: agentDocumentContextsRef.current[sessionId],
    })
    if (!created) return null
    // The title the history shows for the chat: the person's rename, or the one from its first message.
    const title = source ? agentChatTitle(source, readAgentChatIndexForWorkspace(agentDraftsRootRef.current)[sessionId]) : ''
    storeChatHistory(created.id, { replaced: [], branch: { title, transcript } })
    return created
  }, [agentSessions, createNewAgentChat, storeChatHistory])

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

  const stopAgentMessage = useCallback((sessionId: number) => {
    // Esc or Stop: what was queued waits until the person sends again.
    setQueueHeld(sessionId, true)
    // The runtime stops the turn (an external agent too); the stream then ends.
    void Promise.resolve().then(() => cancelAgentTurn(sessionId)).catch(() => undefined)
    agentAbortControllers.current[sessionId]?.abort()
    delete agentAbortControllers.current[sessionId]
    markSessionBusy(sessionId, false)
    onFeedback('Agent task stopped')
  }, [markSessionBusy, onFeedback, setQueueHeld])

  const answerAgentPermission = useCallback(async (sessionId: number, callId: string, optionId: string) => {
    try {
      await answerAgentApproval(sessionId, { call_id: callId, option_id: optionId })
    } catch (requestError: any) {
      onError(requestError?.message || i18next.t('errors.permissionGone', { ns: 'agent' }))
      void syncSessionEvents(sessionId).catch(() => undefined)
    }
  }, [onError, syncSessionEvents])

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

  const isAgentLockedRef = useRef(isAgentLocked)
  isAgentLockedRef.current = isAgentLocked

  /**
   * Whether a chat is unused, read as it is now: its log read to the end without a failure and holding no turn,
   * nothing running in it, and no conversation branched into it. A chat whose log is still loading is not.
   */
  const isUnusedChat = useCallback((sessionId: number) => {
    const view = agentSessionViewsRef.current[sessionId]
    return Boolean(view) && !view.turns.length
      && !agentSessionSyncs.current.has(sessionId)
      && !agentSessionReadFailures.current.has(sessionId)
      && !agentSendInFlightSessions.current.has(sessionId)
      && !agentChatHistoriesRef.current[sessionId]?.branch
      && !isAgentLockedRef.current(sessionId)
  }, [])

  // What the composers hold as last rendered: a switch reads them once its new chat exists, not when it was asked.
  const agentDraftsRef = useRef(agentDrafts)
  agentDraftsRef.current = agentDrafts
  const agentPastedTextsRef = useRef(agentPastedTexts)
  agentPastedTextsRef.current = agentPastedTexts
  const agentLocalSourcesRef = useRef(agentLocalSources)
  agentLocalSourcesRef.current = agentLocalSources

  /** Whether a chat's composer holds something: a typed message, a pasted text, a local source or an attached document. */
  const composerHolds = useCallback((sessionId: number) => Boolean(
    agentDraftsRef.current[sessionId]?.trim()
      || agentPastedTextsRef.current[sessionId]?.length
      || agentLocalSourcesRef.current[sessionId]?.length
      || agentDocumentContextsRef.current[sessionId]?.attached.length,
  ), [])

  /**
   * Moves what a chat's composer holds now (its message, pasted texts and local sources) to another chat, and gives
   * it the chat's documents: those attached and those taken out.
   */
  const moveComposer = useCallback((from: number, to: number) => {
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
    const sources = agentLocalSourcesRef.current[from] || []
    if (sources.length) {
      writeAgentLocalSourcesForSession(agentDraftsRootRef.current, to, sources)
      writeAgentLocalSourcesForSession(agentDraftsRootRef.current, from, [])
      setAgentLocalSources((current) => {
        const next = { ...current, [to]: sources }
        delete next[from]
        return next
      })
    }
    const documents = agentDocumentContextsRef.current[from]
    if (documents) storeAgentDocumentContext(to, documents)
  }, [storeAgentDocumentContext, storeAgentDraft])

  /**
   * Starts a conversation with another agent and makes it the default for new ones. An external agent keeps its
   * context in its own process, so a conversation never changes agent.
   *
   * Once the new chat exists, what the old chat's composer holds then and its documents go to it. An agent in a
   * terminal takes no composer, so a chat whose composer holds something stays as it is, in the history. The old
   * chat's log is then read to its end again (after any read under way: another window may have added a turn since),
   * and the chat is deleted only when that read found it unused (`isUnusedChat`). A workspace left meanwhile ends the
   * switch where it is.
   */
  const switchAgent = useCallback(async (sessionId: number | null, agent: AgentId) => {
    if (sessionId !== null && isAgentLocked(sessionId)) return
    const generation = workspaceGenerationRef.current
    const left = () => workspaceGenerationRef.current !== generation
    rememberDefaultAgent(agent)
    const created = await createNewAgentChat({ focusTab: true, agent })
    if (!created || sessionId === null || left()) return
    if (isTerminalAgent(agent, agents) && composerHolds(sessionId)) return
    moveComposer(sessionId, created.id)
    await agentSessionSyncs.current.get(sessionId)?.catch(() => undefined)
    if (left()) return
    await syncSessionEvents(sessionId).catch(() => undefined)
    // An unused conversation would only clutter the history.
    if (!left() && isUnusedChat(sessionId)) await deleteAgentChat(sessionId)
  }, [agents, composerHolds, createNewAgentChat, deleteAgentChat, isAgentLocked, isUnusedChat, moveComposer, rememberDefaultAgent, syncSessionEvents])

  /**
   * Reads a session's log again, after any read already under way (which may have started before what is read for):
   * a terminal session's, once the agent exits, for the changes card. A failure is reported.
   */
  const reloadAgentSessionEvents = useCallback(async (sessionId: number) => {
    await agentSessionSyncs.current.get(sessionId)?.catch(() => undefined)
    try {
      await syncSessionEvents(sessionId)
    } catch (requestError: any) {
      onError(requestError?.message || i18next.t('errors.loadMessages', { ns: 'agent' }))
    }
  }, [onError, syncSessionEvents])

  return {
    agents,
    answerAgentPermission,
    reloadAgentSessionEvents,
    reportError: onError,
    switchAgent,
    isAgentLocked,
    markTerminalUsed,
    agentBusySessions,
    agentDrafts,
    agentPastedTexts,
    agentQueues,
    agentQueueHeld,
    addAgentPastedText,
    removeAgentPastedText,
    queueAgentDraft,
    editQueuedAgentDraft,
    removeQueuedAgentDraft,
    sendQueuedAgentDraft,
    agentDocumentContexts,
    agentLocalSources,
    mentionableDocuments,
    agentModelOptions,
    agentModifiedDocumentPaths,
    agentPendingUserText,
    agentSendFailures,
    agentSessions,
    continueAgentTurn,
    retryAgentTurn,
    regenerateAgentTurn,
    editAgentMessage,
    branchAgentChat,
    agentChatHistories,
    agentSessionViews,
    clearPendingFocusedSessionId: () => setPendingFocusedSessionId(null),
    createNewAgentChat,
    addAgentLocalSource,
    clearModifiedDocumentPath,
    deleteAgentChat,
    suspendAgentChat,
    handleAgentModelChange,
    openAgentSession,
    pendingFocusedSessionId,
    refreshAgentSessions,
    removeAgentDocumentContext,
    followAgentOpenDocument,
    takeAgentTurn,
    resolvedAgentModelKey,
    resolveAgentDocumentContext,
    resolveAgentDocumentContexts,
    removeAgentLocalSource,
    respondToAgentShellApproval,
    selectedAgentModel,
    sendAiComposerMessage,
    sendAgentContextAction,
    addAgentDocumentContext,
    setAgentDraft,
    setAgentModifiedDocumentPaths,
    stopAgentMessage,
  }
}
