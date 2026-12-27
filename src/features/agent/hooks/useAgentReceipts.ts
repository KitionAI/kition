import { useCallback, useEffect, useRef, useState } from 'react'
import i18next from 'i18next'
import { answerAgentApproval, listAgentSessionEvents } from '@/api/agent'
import type { AgentStreamNotification } from '@/api/agentStream'
import {
  applySessionEvent,
  emptyAgentSessionView,
  SESSION_EVENTS_PAGE,
  type AgentSessionView,
  type AgentTurnView,
} from '@/features/agent/lib/agentSessionView'
import { stepAgentSession, type AgentEffect } from '@/features/agent/lib/agentEventEffects'
import { agentTurnKeptVersions } from '@/features/agent/lib/agentTurnVersions'
import type { AgentSendFailure } from '@/features/agent/lib/agentTurnError'
import { withoutSession, withSessionFlag } from '@/features/agent/lib/agentSessionRecords'
import { recordAgentTaskDone } from '@/services/desktopState'
import { notifyFromAgentEvent } from '@/services/desktopNotifications'
import { noteProactiveMoment, useProactiveBusy } from '@/features/proactive/public'
import type { AgentWorkspace } from './useAgentWorkspace'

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

/** A page of a session's log that is not a list of events, or that skips one: the log was not read whole. */
class AgentLogIncomplete extends Error {}

/** The turn a live session event ends; `null` for any other event. */
function endedTurn(notification: AgentStreamNotification) {
  return notification.method === 'session.event' && notification.params.event.type === 'turn/end'
    ? notification.params.event.turn
    : null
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

/** Whether a session event ends a turn without an error. */
function cleanTurnEnd(notification: AgentStreamNotification) {
  return notification.method === 'session.event' && notification.params.event.type === 'turn/end' && notification.params.event.reason === 'completed'
}

/** The documents the agent changed, marked until the person looks at them; each change is passed on. */
function useAgentModifiedDocuments(onWorkspaceDocumentsModified?: (paths: string[], sessionId: number) => void | Promise<void>) {
  const [agentModifiedDocumentPaths, setAgentModifiedDocumentPaths] = useState<Set<string>>(new Set())

  const markAgentModifiedDocuments = useCallback((paths: string[], sessionId: number) => {
    setAgentModifiedDocumentPaths((current) => {
      const next = new Set(current)
      paths.forEach((path) => next.add(path))
      return next
    })
    void onWorkspaceDocumentsModified?.(paths, sessionId)
  }, [onWorkspaceDocumentsModified])

  const clearModifiedDocumentPath = useCallback((path: string) => {
    if (!path) return
    setAgentModifiedDocumentPaths((current) => {
      if (!current.has(path)) return current
      const next = new Set(current)
      next.delete(path)
      return next
    })
  }, [])

  return { agentModifiedDocumentPaths, setAgentModifiedDocumentPaths, markAgentModifiedDocuments, clearModifiedDocumentPath }
}

/**
 * What comes back from the runtime for each chat: its view (reduced from the session log and the
 * live stream), the message shown until its turn is logged, a send that failed, which chats run a
 * turn, and the documents the agent changed.
 */
export function useAgentReceipts({ workspace, onError, onWorkspaceDocumentsModified }: {
  workspace: AgentWorkspace
  onError: (message: string) => void
  onWorkspaceDocumentsModified?: (paths: string[], sessionId: number) => void | Promise<void>
}) {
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
  // The latest send of each session that failed before its turn ended in the log; the panel shows it as an error card.
  const [agentSendFailures, setAgentSendFailures] = useState<Record<number, AgentSendFailure>>({})
  const {
    agentModifiedDocumentPaths, setAgentModifiedDocumentPaths, markAgentModifiedDocuments, clearModifiedDocumentPath,
  } = useAgentModifiedDocuments(onWorkspaceDocumentsModified)
  // The turn each session saw end live, from its stream (never from a log read): a reply a screen reader is told of.
  const [agentLiveTurnEnds, setAgentLiveTurnEnds] = useState<Record<number, number>>({})
  // The turn whose turn/end came on the stream after a gap, per session: it counts as live once a log read brings it.
  const pendingLiveTurnEnds = useRef<Map<number, number>>(new Map())
  // Busy per session, so independent chat tabs run at once and Stop stays with the session whose
  // stream is in flight: a send in one chat never waits for, or is skipped because of, another.
  const [agentBusySessions, setAgentBusySessions] = useState<Set<number>>(() => new Set())
  // No proactive surface (tips, the star prompt) while an agent runs.
  useProactiveBusy('agent', agentBusySessions.size > 0)
  // The delayed log read after Stop, per session; cleared when the session
  // or the workspace goes away.
  const agentResyncTimers = useRef<Map<number, number>>(new Map())

  const markSessionBusy = useCallback((sessionId: number, busy: boolean) => {
    setAgentBusySessions((current) => withSessionFlag(current, sessionId, busy))
  }, [])

  const clearResyncTimers = useCallback((sessionId?: number) => {
    for (const [id, timer] of agentResyncTimers.current) {
      if (sessionId !== undefined && id !== sessionId) continue
      window.clearTimeout(timer)
      agentResyncTimers.current.delete(id)
    }
  }, [])
  useEffect(() => () => clearResyncTimers(), [clearResyncTimers])

  const viewOf = useCallback((sessionId: number): AgentSessionView | undefined => agentSessionViewsRef.current[sessionId], [])

  /** The chats open in this window, read as they are now. */
  const openChats = useCallback(() => Object.keys(agentSessionViewsRef.current).map(Number), [])

  const commitSessionView = useCallback((sessionId: number, view: AgentSessionView) => {
    if (agentSessionViewsRef.current[sessionId] === view) return
    agentSessionViewsRef.current = { ...agentSessionViewsRef.current, [sessionId]: view }
    setAgentSessionViews(agentSessionViewsRef.current)
  }, [])

  const setSendFailure = useCallback((sessionId: number, failure: AgentSendFailure | null) => {
    setAgentSendFailures((current) => failure ? { ...current, [sessionId]: failure } : withoutSession(current, sessionId))
  }, [])

  const setPendingUserText = useCallback((sessionId: number, text: string) => {
    setAgentPendingUserText((current) => {
      if ((current[sessionId] || '') === text) return current
      return text ? { ...current, [sessionId]: text } : withoutSession(current, sessionId)
    })
  }, [])

  const markLiveTurnEnd = useCallback((sessionId: number, turn: number) => {
    setAgentLiveTurnEnds((current) => current[sessionId] === turn ? current : { ...current, [sessionId]: turn })
  }, [])

  /**
   * Reads the session log after the view's cursor, page by page, into the
   * view. Synced events fire no effects: they already happened. One read
   * per session runs at a time; a second call joins it. A page that is not a
   * list of events, or that skips one, fails the read: the chat's log is then
   * not known whole, so it never counts as empty. A read that ends once its
   * workspace was left is dropped, a failure too: the numbers of its sessions
   * mean nothing in the one shown now.
   */
  const syncSessionEvents = useCallback((sessionId: number) => {
    const running = agentSessionSyncs.current.get(sessionId)
    if (running) return running
    const { generation } = workspace
    const sync: Promise<void> = (async () => {
      try {
        for (;;) {
          const cursor = (agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView()).cursor
          const page = await listAgentSessionEvents(sessionId, cursor)
          if (workspace.generation !== generation) return
          const items = page?.items
          if (!Array.isArray(items)) throw new AgentLogIncomplete()
          const view = items.reduce(applySessionEvent, agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView())
          commitSessionView(sessionId, view)
          const pending = pendingLiveTurnEnds.current.get(sessionId)
          if (pending !== undefined && view.turns.some((turn) => turn.turn === pending && turn.end)) {
            pendingLiveTurnEnds.current.delete(sessionId)
            markLiveTurnEnd(sessionId, pending)
          }
          // An event the view could not take lies past one the page skipped.
          if (items.some((event) => event.seq > view.cursor)) throw new AgentLogIncomplete()
          if (items.length < SESSION_EVENTS_PAGE || view.cursor === cursor) break
        }
        agentSessionReadFailures.current.delete(sessionId)
      } catch (error) {
        if (workspace.generation !== generation) return
        agentSessionReadFailures.current.add(sessionId)
        throw error
      }
    })().finally(() => {
      if (agentSessionSyncs.current.get(sessionId) === sync) agentSessionSyncs.current.delete(sessionId)
    })
    agentSessionSyncs.current.set(sessionId, sync)
    return sync
  }, [commitSessionView, markLiveTurnEnd, workspace])

  /** Reduces one live notification into the session's view and runs what it asks for. */
  const receiveNotification = useCallback((
    sessionId: number,
    notification: AgentStreamNotification,
    runEffect: (effect: AgentEffect) => void,
  ) => {
    const before = agentSessionViewsRef.current[sessionId] ?? emptyAgentSessionView()
    const step = stepAgentSession(before, notification)
    if (step.gap) {
      // Events went missing: read the log, then follow the stream again. A turn that ended here still ended live.
      const ended = endedTurn(notification)
      if (ended !== null) pendingLiveTurnEnds.current.set(sessionId, ended)
      void syncSessionEvents(sessionId).catch(() => undefined)
      return
    }
    commitSessionView(sessionId, step.view)
    if (notification.method === 'session.event' && notification.params.event.type === 'user/message') {
      setPendingUserText(sessionId, '')
    }
    const ended = step.view.cursor > before.cursor ? endedTurn(notification) : null
    if (ended !== null) markLiveTurnEnd(sessionId, ended)
    step.effects.forEach(runEffect)
    const desktopNotification = step.view.cursor > before.cursor ? notificationOf(notification) : null
    if (step.view.cursor > before.cursor && cleanTurnEnd(notification)) void recordAgentTaskDone()
    if (ended !== null) {
      const generation = workspace.generation
      noteTurnEnded(cleanTurnEnd(notification), step.view.turns.at(-1), {
        expectedRoot: workspace.root,
        current: () => workspace.generation === generation,
      })
    }
    if (desktopNotification) void notifyFromAgentEvent(desktopNotification)
  }, [commitSessionView, markLiveTurnEnd, setPendingUserText, syncSessionEvents, workspace])

  /** After Stop: the runtime logs the stopped turn a moment after the stream closes, so the log is read again then. */
  const resyncAfterStop = useCallback((sessionId: number) => {
    clearResyncTimers(sessionId)
    agentResyncTimers.current.set(sessionId, window.setTimeout(() => {
      agentResyncTimers.current.delete(sessionId)
      void syncSessionEvents(sessionId).catch(() => undefined)
    }, 1000))
  }, [clearResyncTimers, syncSessionEvents])

  const answerAgentPermission = useCallback(async (sessionId: number, callId: string, optionId: string) => {
    try {
      await answerAgentApproval(sessionId, { call_id: callId, option_id: optionId })
    } catch (requestError: any) {
      onError(requestError?.message || i18next.t('errors.permissionGone', { ns: 'agent' }))
      void syncSessionEvents(sessionId).catch(() => undefined)
    }
  }, [onError, syncSessionEvents])

  /**
   * Reads a session's log again, after any read already under way (which may have started before what is read for):
   * a terminal session's, once the agent exits, for the changes card. A failure is reported.
   */
  const reloadAgentSessionEvents = useCallback(async (sessionId: number) => {
    const { generation } = workspace
    await agentSessionSyncs.current.get(sessionId)?.catch(() => undefined)
    if (workspace.generation !== generation) return
    try {
      await syncSessionEvents(sessionId)
    } catch (requestError: any) {
      onError(requestError?.message || i18next.t('errors.loadMessages', { ns: 'agent' }))
    }
  }, [onError, syncSessionEvents, workspace])

  /** The read of a session's log under way, if any. */
  const logReadOf = useCallback((sessionId: number): Promise<void> | undefined => agentSessionSyncs.current.get(sessionId), [])

  /** Whether a session's log was read to its end without a failure and holds no turn, read as it is now. */
  const isLogEmpty = useCallback((sessionId: number) => {
    const view = agentSessionViewsRef.current[sessionId]
    return Boolean(view) && !view.turns.length
      && !agentSessionSyncs.current.has(sessionId)
      && !agentSessionReadFailures.current.has(sessionId)
  }, [])

  /** Another workspace: nothing of the last one's sessions stays. */
  const resetReceipts = useCallback(() => {
    clearResyncTimers()
    agentSessionViewsRef.current = {}
    agentSessionSyncs.current.clear()
    agentSessionReadFailures.current.clear()
    setAgentSessionViews({})
    setAgentPendingUserText({})
    setAgentSendFailures({})
    setAgentModifiedDocumentPaths(new Set())
    setAgentLiveTurnEnds({})
    pendingLiveTurnEnds.current.clear()
    setAgentBusySessions(new Set())
  }, [clearResyncTimers])

  /** A deleted chat: its view, pending message and failure go. */
  const forgetReceipts = useCallback((sessionId: number) => {
    if (sessionId in agentSessionViewsRef.current) {
      agentSessionViewsRef.current = withoutSession(agentSessionViewsRef.current, sessionId)
      setAgentSessionViews(agentSessionViewsRef.current)
    }
    agentSessionReadFailures.current.delete(sessionId)
    setAgentPendingUserText((current) => withoutSession(current, sessionId))
    setAgentSendFailures((current) => withoutSession(current, sessionId))
    setAgentLiveTurnEnds((current) => withoutSession(current, sessionId))
    pendingLiveTurnEnds.current.delete(sessionId)
  }, [])

  return {
    agentSessionViews,
    agentPendingUserText,
    agentSendFailures,
    agentModifiedDocumentPaths,
    setAgentModifiedDocumentPaths,
    agentLiveTurnEnds,
    agentBusySessions,
    markSessionBusy,
    clearResyncTimers,
    viewOf,
    openChats,
    commitSessionView,
    setSendFailure,
    setPendingUserText,
    syncSessionEvents,
    receiveNotification,
    resyncAfterStop,
    markAgentModifiedDocuments,
    clearModifiedDocumentPath,
    answerAgentPermission,
    reloadAgentSessionEvents,
    logReadOf,
    isLogEmpty,
    resetReceipts,
    forgetReceipts,
  }
}
