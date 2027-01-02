import { useCallback, useEffect, useRef } from 'react'
import i18next from 'i18next'
import { deleteAgentSession } from '@/api/agent'
import { sessionAgentId } from '@/features/agent/lib/agentDefault'
import { carryOverChatNames } from '@/features/agent/lib/agentChatCarryOver'
import { forgetAgentChat } from '@/features/agent/lib/agentChatDelete'
import { agentChatTitle } from '@/features/agent/lib/agentChatIndex'
import { agentTranscriptUpTo } from '@/features/agent/lib/agentChatHistory'
import { isDesktopRuntime, type WorkspaceDocumentTreeItem } from '@/services/desktop'
import type { DesktopSettingsState } from '@/types/desktopSettings'
import { isWebPreviewMode } from '@/lib/runtimeMode'
import { useAgentChatHistories } from './useAgentChatHistories'
import { useAgentChats } from './useAgentChats'
import { useAgentComposerDrafts } from './useAgentComposerDrafts'
import { useAgentDocumentContexts } from './useAgentDocumentContexts'
import { useAgentReceipts } from './useAgentReceipts'
import { useAgentFollowups } from './useAgentFollowups'
import { useAgentListedChats } from './useAgentListedChats'
import { useAgentSending } from './useAgentSending'
import type { AgentSendingOptions } from './useAgentTurnStream'
import { useAgentQueue } from './useAgentQueue'
import { useAgentSwitch } from './useAgentSwitch'
import { useAgentWorkspace } from './useAgentWorkspace'

type UseWorkspaceAgentOptions = Pick<
  AgentSendingOptions,
  'onError' | 'onFeedback' | 'ensureHostedAccountReady' | 'onWorkspaceArtifactsSaved' | 'prepareActiveDocument' | 'getTurnContext'
> & {
  settings: DesktopSettingsState
  rootPath: string
  workspaceTreeItems?: WorkspaceDocumentTreeItem[]
  onSettingsSaved?: (settings: DesktopSettingsState) => void
  onWorkspaceDocumentsModified?: (paths: string[], sessionId: number) => void | Promise<void>
  silentInitialSessionLoad?: boolean
}

/**
 * AI Chat of a workspace: its chats (`useAgentChats`), what the runtime sends back for each
 * (`useAgentReceipts`), the documents each works on (`useAgentDocumentContexts`), what each
 * composer holds (`useAgentComposerDrafts`), the sends (`useAgentSending`, `useAgentTurnStream`)
 * and the messages sent again (`useAgentFollowups`); here they are joined for what spans them:
 * another workspace, and deleting, branching and switching a chat.
 */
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
  const workspace = useAgentWorkspace()
  const receipts = useAgentReceipts({ workspace, onError, onWorkspaceDocumentsModified })
  const documents = useAgentDocumentContexts({ workspaceTreeItems, getTurnContext })
  const composer = useAgentComposerDrafts({ workspace, takeAgentTurn: documents.takeAgentTurn })
  const histories = useAgentChatHistories()
  const onListed = useAgentListedChats({ workspace, receipts, composer, documents, histories })
  const chats = useAgentChats({
    workspace,
    settings,
    onError,
    onFeedback,
    onSettingsSaved,
    agentSessionViews: receipts.agentSessionViews,
    agentBusySessions: receipts.agentBusySessions,
    viewOf: receipts.viewOf,
    commitSessionView: receipts.commitSessionView,
    openChats: receipts.openChats,
    syncSessionEvents: receipts.syncSessionEvents,
    initialDocumentContext: documents.initialDocumentContext,
    startDocumentContexts: documents.startDocumentContexts,
    keepDocumentContextsFor: documents.keepDocumentContextsFor,
    histories,
    onListed,
  })
  const sending = useAgentSending({
    workspace,
    onError,
    onFeedback,
    ensureHostedAccountReady,
    onWorkspaceArtifactsSaved,
    prepareActiveDocument,
    chats,
    receipts,
    documents,
    composer,
  })
  const { resetReceipts, forgetReceipts, markSessionBusy, viewOf } = receipts
  const { resetDocumentContexts, forgetDocumentContexts, refreshMentionableDocuments, documentContextsOf } = documents
  const { agentDrafts, resetComposerDrafts, forgetComposerDrafts, storeAgentDraft } = composer
  const {
    agents, agentSessions, resetChats, forgetChat, refreshAgentSessions, loadAgents, createNewAgentChat, chatHistoryOf,
    isAgentLocked,
  } = chats
  const { abortSending, keepSending, resetSending, forgetSending } = sending

  // Before the reset below: its effect runs first, so the queues of a workspace just left are not taken for messages of
  // the one opened.
  const { sendQueuedAgentDraft } = useAgentQueue({ composer, receipts, sending })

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
    workspace.root = nextRoot
    workspace.generation += 1
    workspace.deletedChats = new Set()
    const unlisted = !nextRoot || isWebPreviewMode()
    resetChats(unlisted)
    resetSending()
    resetReceipts()
    resetComposerDrafts()
    resetDocumentContexts()

    if (unlisted) {
      return
    }
    void refreshAgentSessions(undefined, { silent: silentInitialSessionLoad })
      .then(() => carryOverChatNames(nextRoot))
      .then((carried) => (carried ? refreshAgentSessions(undefined, { silent: true }) : undefined))
    loadAgents()
    if (workspaceTreeItems === undefined) {
      void refreshMentionableDocuments()
    }
  }, [
    loadAgents, refreshAgentSessions, refreshMentionableDocuments, resetChats, resetComposerDrafts, resetDocumentContexts,
    resetReceipts, resetSending, rootPath, silentInitialSessionLoad, workspace, workspaceTreeItems,
  ])

  /**
   * Deletes a chat in the runtime and forgets what this computer kept of it; false when the runtime refused, or keeps
   * a chat that was only to go when it is `unused`. A workspace left while the runtime deleted keeps the state of the
   * one shown now as it is.
   */
  const deleteAgentChat = useCallback(async (sessionId: number, unused?: true) => {
    const root = workspace.root
    abortSending(sessionId)

    try {
      const answer = unused ? await deleteAgentSession(sessionId, { unused }) : await deleteAgentSession(sessionId)
      if (answer?.deleted === false) {
        if (workspace.root === root) keepSending(sessionId)
        return false
      }
    } catch (requestError: any) {
      if (workspace.root === root) {
        // The runtime kept the chat: its sends go on, and its queue is as it was (a stopped turn does not hold it).
        keepSending(sessionId)
        onError(requestError?.message || i18next.t('errors.deleteSession', { ns: 'agent' }))
      }
      return false
    }
    forgetAgentChat(root, sessionId)
    if (workspace.root !== root) return true

    forgetChat(sessionId)
    forgetReceipts(sessionId)
    forgetComposerDrafts(sessionId)
    forgetDocumentContexts(sessionId)
    forgetSending(sessionId)
    markSessionBusy(sessionId, false)
    return true
  }, [
    abortSending, forgetChat, forgetComposerDrafts, forgetDocumentContexts, forgetReceipts, forgetSending, keepSending,
    markSessionBusy, onError, workspace,
  ])

  /**
   * Branch into a new chat from turn `turn`: a new chat with the same agent and documents, carrying the
   * conversation up to that turn. A session cannot be copied, so the conversation goes to the agent as context with
   * the new chat's messages. The new chat is created with its conversation, so a workspace left meanwhile keeps both
   * and the one shown now gets neither.
   */
  const branchAgentChat = useCallback(async (sessionId: number, turn: number) => {
    const view = viewOf(sessionId)
    if (!view) return null
    const source = agentSessions.find((item) => item.id === sessionId)
    const transcript = agentTranscriptUpTo(view, chatHistoryOf(sessionId), turn)
    // The title the history shows for the chat: the person's rename, or the one from its first message.
    const title = source ? agentChatTitle(source) : ''
    return createNewAgentChat({
      focusTab: true,
      agent: sessionAgentId(source),
      documentContext: documentContextsOf(sessionId),
      history: { replaced: [], branch: { title, transcript } },
    })
  }, [agentSessions, chatHistoryOf, createNewAgentChat, documentContextsOf, viewOf])

  const followups = useAgentFollowups({ chats, receipts, sending })

  const { switchAgent } = useAgentSwitch({ workspace, chats, receipts, documents, composer, sending, deleteAgentChat })

  return {
    agents,
    answerAgentPermission: receipts.answerAgentPermission,
    reloadAgentSessionEvents: receipts.reloadAgentSessionEvents,
    reportError: onError,
    switchAgent,
    isAgentLocked,
    markTerminalUsed: chats.markTerminalUsed,
    agentBusySessions: receipts.agentBusySessions,
    agentDrafts,
    agentPastedTexts: composer.agentPastedTexts,
    agentQueues: composer.agentQueues,
    agentQueueHeld: composer.agentQueueHeld,
    addAgentPastedText: composer.addAgentPastedText,
    removeAgentPastedText: composer.removeAgentPastedText,
    queueAgentDraft: composer.queueAgentDraft,
    editQueuedAgentDraft: composer.editQueuedAgentDraft,
    removeQueuedAgentDraft: composer.removeQueuedAgentDraft,
    sendQueuedAgentDraft,
    agentDocumentContexts: documents.agentDocumentContexts,
    agentLocalSources: documents.agentLocalSources,
    mentionableDocuments: documents.mentionableDocuments,
    agentModelOptions: chats.agentModelOptions,
    agentModifiedDocumentPaths: receipts.agentModifiedDocumentPaths,
    agentPendingUserText: receipts.agentPendingUserText,
    agentSendFailures: receipts.agentSendFailures,
    agentLiveTurnEnds: receipts.agentLiveTurnEnds,
    agentSessions,
    agentSessionsListed: chats.listedRoot === (rootPath || ''),
    continueAgentTurn: followups.continueAgentTurn,
    retryAgentTurn: followups.retryAgentTurn,
    regenerateAgentTurn: followups.regenerateAgentTurn,
    editAgentMessage: followups.editAgentMessage,
    branchAgentChat,
    agentChatHistories: chats.agentChatHistories,
    agentSessionViews: receipts.agentSessionViews,
    clearPendingFocusedSessionId: () => chats.setPendingFocusedSessionId(null),
    createNewAgentChat,
    addAgentLocalSource: documents.addAgentLocalSource,
    clearModifiedDocumentPath: receipts.clearModifiedDocumentPath,
    deleteAgentChat,
    updateAgentChat: chats.updateAgentChat,
    suspendAgentChat: composer.suspendAgentChat,
    handleAgentModelChange: chats.handleAgentModelChange,
    openAgentSession: chats.openAgentSession,
    pendingFocusedSessionId: chats.pendingFocusedSessionId,
    refreshAgentSessions,
    removeAgentDocumentContext: documents.removeAgentDocumentContext,
    followAgentOpenDocument: documents.followAgentOpenDocument,
    takeAgentTurn: documents.takeAgentTurn,
    resolvedAgentModelKey: chats.resolvedAgentModelKey,
    resolveAgentDocumentContext: documents.resolveAgentDocumentContext,
    resolveAgentDocumentContexts: documents.resolveAgentDocumentContexts,
    removeAgentLocalSource: documents.removeAgentLocalSource,
    respondToAgentShellApproval: followups.respondToAgentShellApproval,
    selectedAgentModel: chats.selectedAgentModel,
    sendAiComposerMessage: followups.sendAiComposerMessage,
    sendAgentContextAction: followups.sendAgentContextAction,
    addAgentDocumentContext: documents.addAgentDocumentContext,
    setAgentDraft: storeAgentDraft,
    setAgentModifiedDocumentPaths: receipts.setAgentModifiedDocumentPaths,
    stopAgentMessage: sending.stopAgentMessage,
  }
}
