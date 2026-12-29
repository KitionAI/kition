import { lazy, Suspense, type ComponentProps } from 'react'

import type { getKitionAccountLinks, useKitionAccount } from '@/features/account/public'
import type { AgentStatus } from '@/api/agent'
import type { SettingsTarget } from '@/features/settings/public'
import {
  AgentPicker, agentCreditsOf, agentSessionChanges, emptyAgentSessionView, isTerminalAgent, sessionAgentId, useAiChoice,
  type useWorkspaceAgent,
} from '@/features/agent/public'
import type { WorkspaceAgentSidebar as WorkspaceAgentSidebarComponent } from '@/features/workspace/components/WorkspaceAgentSidebar'
import { deriveAgentPaneContext } from '@/features/workspace/lib/agentPaneContext'
import type { WorkspaceTab } from '@/features/workspace/lib/workspace'
import type { AgentPanelEmptyState } from '@/features/workspace/hooks/useWorkspaceAgentPanel'
import { getWorkspaceDisplayName } from '@/features/workspace/lib/workspacePersistence'
import { isDesktopRuntime, openExternalURL } from '@/services/desktop'

const WorkspaceAgentSidebar = lazy(() =>
  import('@/features/workspace/components/WorkspaceAgentSidebar').then((module) => ({ default: module.WorkspaceAgentSidebar })),
)

type WorkspaceAgent = ReturnType<typeof useWorkspaceAgent>
type PanelProps = NonNullable<ComponentProps<typeof WorkspaceAgentSidebarComponent>['panelProps']>
type TerminalProps = NonNullable<ComponentProps<typeof WorkspaceAgentSidebarComponent>['terminalProps']>

export type WorkspaceAgentPaneProps = {
  rootPath: string
  agent: WorkspaceAgent
  session: WorkspaceAgent['agentSessions'][number] | null
  /** What the pane says while `session` is null. */
  emptyState?: AgentPanelEmptyState
  activeWorkspaceTab: WorkspaceTab | undefined
  activeWorkspaceDocumentPath: string
  /** The design editor supplies its own empty-state copy for the chat. */
  kitionAccount: ReturnType<typeof useKitionAccount>
  kitionAccountLinks: ReturnType<typeof getKitionAccountLinks>
  onOpenSettings?: (target: SettingsTarget) => void
  onAddLocalSource: () => void
  onSend: (sessionId: number) => void
  onOpenDocument: (path: string) => void
  onReviewModifiedArtifact: (path: string) => void
  /** Imports dropped files as attachments and resolves to their workspace paths. */
  onImportFiles: (files: File[], target: 'attachments') => Promise<string[]>
  /** The documents open in the workspace's tabs, for the composer's @ menu. */
  openDocumentPaths?: string[]
  /** The composer's `/new`. */
  onNewChat?: () => void
  /** The composer's `/history`. */
  onOpenHistory?: () => void
}

/** The view of a session whose log has not been read yet. */
const EMPTY_VIEW = emptyAgentSessionView()

/**
 * The Agent sidebar for the active session: wires the chat panel to the
 * session's view (reduced from its event log), drafts, and local sources,
 * plus the model and hosted-account controls. Renders nothing when
 * no session is active so the sidebar can show its empty state.
 */
export function WorkspaceAgentPane({
  rootPath,
  agent,
  session,
  emptyState = 'none',
  activeWorkspaceTab,
  activeWorkspaceDocumentPath,
  kitionAccount,
  kitionAccountLinks,
  onOpenSettings,
  onAddLocalSource,
  onSend,
  onOpenDocument,
  onReviewModifiedArtifact,
  onImportFiles,
  openDocumentPaths,
  onNewChat,
  onOpenHistory,
}: WorkspaceAgentPaneProps) {
  const agentId = sessionAgentId(session)
  const external = agentId === 'kition' ? null : agent.agents.find((item) => item.id === agentId)
  // Kition credits matter only while Kition Agent answers on a Kition Cloud model.
  const hosted = agent.selectedAgentModel?.providerKind === 'kition_console'
  const credits = hosted ? agentCreditsOf(kitionAccount.state.session) : null
  const installAgent = (item: AgentStatus) => { if (item.install_url) void openExternalURL(item.install_url) }
  const aiChoice = useAiChoice()
  const openAiSettings = (target: SettingsTarget) => onOpenSettings?.(target)
  // The terminal's bar offers the agents; the chat's composer has its own agent and model control.
  const picker = session && agent.agents.length > 1 ? (
    <AgentPicker
      agents={agent.agents}
      value={agentId}
      locked={agent.isAgentLocked(session.id)}
      disabled={agent.agentBusySessions.has(session.id)}
      onInstall={installAgent}
      onChange={(id) => void agent.switchAgent(session.id, id)}
      kitionCredits={credits?.balance}
    />
  ) : undefined
  const terminalProps: TerminalProps | null = session && isTerminalAgent(agentId, agent.agents)
    ? {
      sessionId: session.id,
      agentId,
      agentName: external?.name ?? agentId,
      // Its bar names the agent already; a terminal in use keeps it.
      agentPicker: agent.isAgentLocked(session.id) ? undefined : picker,
      currentDocumentPath: activeWorkspaceDocumentPath,
      onError: agent.reportError,
      onUsed: () => agent.markTerminalUsed(session.id),
      // What the session changed: the kit writes the runtime logs for a terminal agent, with their receipts, read
      // from the log again once the agent exits and shown then.
      changes: agentSessionChanges((agent.agentSessionViews[session.id] ?? EMPTY_VIEW).turns),
      onOpenDocument: onReviewModifiedArtifact,
      onEnded: () => void agent.reloadAgentSessionEvents(session.id),
    }
    : null
  const panelProps: PanelProps | null = session && !terminalProps
    ? {
      session,
      view: agent.agentSessionViews[session.id] ?? EMPTY_VIEW,
      pendingUserText: agent.agentPendingUserText[session.id] || '',
      draft: agent.agentDrafts[session.id] || '',
      busy: agent.agentBusySessions.has(session.id),
      currentDocumentPath: activeWorkspaceDocumentPath,
      modelOptions: agent.agentModelOptions,
      selectedModelKey: agent.resolvedAgentModelKey,
      needsModelConfig: !agent.selectedAgentModel?.runtimeModel,
      hostedAccountStatus: hosted ? kitionAccount.state.status : undefined,
      hostedCredits: credits,
      sendFailure: agent.agentSendFailures[session.id] ?? null,
      liveEndedTurn: agent.agentLiveTurnEnds[session.id] ?? null,
      onRetry: (text: string) => agent.retryAgentTurn(session.id, text),
      onContinue: () => agent.continueAgentTurn(session.id),
      chatHistory: agent.agentChatHistories[session.id],
      onRegenerate: (turn: number) => agent.regenerateAgentTurn(session.id, turn),
      onEditMessage: (turn: number, text: string) => agent.editAgentMessage(session.id, turn, text),
      onBranch: (turn: number) => void agent.branchAgentChat(session.id, turn),
      mentionableDocuments: agent.mentionableDocuments,
      // The chips: the open document (unless taken out of this chat) and the documents added on purpose.
      documentContextPaths: agent.resolveAgentDocumentContexts(session.id, activeWorkspaceDocumentPath),
      // The open document is in the chips by itself; only these were added on purpose.
      attachedDocumentPaths: agent.agentDocumentContexts[session.id]?.attached ?? [],
      localSources: agent.agentLocalSources[session.id] || [],
      onDraftChange: (value: string) => agent.setAgentDraft(session.id, value),
      onAddLocalSource,
      onAddDocumentContext: (path: string) => agent.addAgentDocumentContext(session.id, path),
      onRemoveDocumentContext: (path: string) => agent.removeAgentDocumentContext(session.id, path, activeWorkspaceDocumentPath),
      onRemoveLocalSource: (sourceId: string) => agent.removeAgentLocalSource(session.id, sourceId),
      onSend: () => onSend(session.id),
      onStop: () => agent.stopAgentMessage(session.id),
      onConfigureModel: onOpenSettings ? () => onOpenSettings({ page: 'models', row: 'providers.apiKey' }) : () => {},
      onHostedAccountConnect: () => void kitionAccount.ensureReady(),
      onHostedAccountCancel: kitionAccount.cancelConnect,
      onHostedAccountBilling: () => void openExternalURL(kitionAccountLinks.topup),
      onModelChange: (value: string) => void agent.handleAgentModelChange(value),
      onOpenArtifact: onOpenDocument,
      onReviewModifiedArtifact,
      onShellApprovalDecision: (request, decision) => agent.respondToAgentShellApproval(session.id, request, decision),
      onImportFiles: isDesktopRuntime() ? (files) => onImportFiles(files, 'attachments') : undefined,
      externalAgentName: external ? external.name : agentId === 'kition' ? '' : agentId,
      onAgentPermission: (callId: string, optionId: string) => agent.answerAgentPermission(session.id, callId, optionId),
      agents: agent.agents,
      agentId,
      agentLocked: agent.isAgentLocked(session.id),
      onAgentChange: (id) => void agent.switchAgent(session.id, id),
      onInstallAgent: installAgent,
      openDocumentPaths,
      pastedTexts: agent.agentPastedTexts[session.id],
      onPasteText: (text: string) => agent.addAgentPastedText(session.id, text),
      onRemovePastedText: (id: string) => agent.removeAgentPastedText(session.id, id),
      queue: agent.agentQueues[session.id],
      queueHeld: agent.agentQueueHeld.has(session.id),
      onQueue: ({ next }) => agent.queueAgentDraft(session.id, { next }),
      onEditQueued: (id: string, text: string) => agent.editQueuedAgentDraft(session.id, id, text),
      onRemoveQueued: (id: string) => agent.removeQueuedAgentDraft(session.id, id),
      onSendQueued: (id: string) => agent.sendQueuedAgentDraft(session.id, id),
      onNewChat,
      onOpenHistory,
      // Same mapping as the Agent's system prompt so the empty-state copy
      // matches the pane the user is looking at before the first message.
      paneContext: deriveAgentPaneContext(activeWorkspaceTab),
      // Kition Agent with no AI set up asks how to use AI, inline; an agent of this computer brings its own.
      aiChoice: aiChoice.asking && agentId === 'kition'
        ? {
          workspaceName: getWorkspaceDisplayName(rootPath),
          agents: agent.agents.filter((item) => item.kind !== 'builtin'),
          onAccountReady: () => aiChoice.choose('account'),
          onApiKey: () => {
            aiChoice.choose('apiKey')
            openAiSettings({ page: 'models', row: 'providers.apiKey' })
          },
          onUseAgent: (item: AgentStatus) => {
            aiChoice.choose('localAgent')
            void agent.switchAgent(session.id, item.id)
          },
          onInstallAgent: installAgent,
          onNotNow: () => aiChoice.choose('notNow'),
          onOpenAiSettings: () => openAiSettings({ page: 'models' }),
        }
        : null,
      aiSetupDeferred: aiChoice.choice !== null,
    }
    : null

  return (
    <Suspense fallback={null}>
      <WorkspaceAgentSidebar
        rootPath={rootPath}
        panelProps={panelProps}
        terminalProps={terminalProps}
        emptyState={emptyState}
        onNewChat={onNewChat}
        onOpenHistory={agent.agentSessions.length ? onOpenHistory : undefined}
      />
    </Suspense>
  )
}
