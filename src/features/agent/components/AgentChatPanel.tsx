import type { AgentSessionView } from '../lib/agentSessionView'
import { useEffect, useRef, useState } from 'react'
import type { ComponentProps, KeyboardEvent as ReactKeyboardEvent, ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import type {
  AgentId, AgentLocalSource, AgentSession, AgentStatus,
  AgentShellApprovalDecision, AgentShellApprovalRequest,
} from '@/api/agent'
import { notify } from '@/lib/notify'
import { AgentAiComposer } from './AgentAiComposer'
import { AgentChangedFilesCard, AgentConversation } from './AgentConversation'
import { AgentChatEmptyState } from './AgentChatEmptyState'
import { AgentAiChoice } from './AgentAiChoice'
import { agentFileName } from './agentDocumentIcon'
import { AgentCreditsBanner } from './AgentCreditsBanner'
import { AgentComposerQueue } from './AgentComposerQueue'
import { AgentMenuLayer } from './agentMenuLayer'
import { compareAgentChanges } from './AgentTurnChanges'
import { useAgentReplyAnnouncement } from '../hooks/useAgentReplyAnnouncement'
import { agentTurnChanges } from '../lib/agentTurnChanges'
import type { AgentQueuedMessage } from '../lib/agentMessageQueue'
import type { AgentPastedText } from '../lib/agentComposerInput'
import type { AgentCredits } from '../lib/agentCredits'
import type { AgentSendFailure } from '../lib/agentTurnError'
import type { AgentChatHistory } from '../lib/agentChatHistory'
import type { KitionAccountStatus } from '@/features/account/hooks/useKitionAccount'
import { hostedAccountAction } from '@/features/agent/lib/hostedAccountAction'
import type { AgentMentionableDocument } from '@/features/agent/lib/documentMentions'
import { type AgentPaneContext, type AgentEmptyStarter, agentEmptyState } from '@/features/agent/lib/paneEmptyState'
import { agentEmptyDocument } from '@/features/agent/lib/agentEmptyDocument'
import {
  agentContentMark,
  agentNewContentAnchor,
  type AgentContentMark,
  type AgentNewContentAnchor,
} from '@/features/agent/lib/agentNewContent'
import type { AgentModelOption } from '@/features/agent/lib/agentConfig'
import { cn } from '@/lib/cn'
import { Button } from '@kition/tessera/ui'
import { ArrowDownIcon as ArrowDown } from '@kition/tessera/icons/react'

type AgentChatPanelProps = {
  session: AgentSession
  /** The session as reduced from its event log and live stream. */
  view: AgentSessionView
  /** The visible message just sent, until its turn is logged. */
  pendingUserText?: string
  draft: string
  busy: boolean
  currentDocumentPath?: string
  modelOptions: AgentModelOption[]
  selectedModelKey: string
  needsModelConfig: boolean
  hostedAccountStatus?: KitionAccountStatus
  /** The Kition credits behind a Kition Cloud model, when the account reports them. */
  hostedCredits?: AgentCredits | null
  /** The session's latest send, when it failed before its turn ended in the log. */
  sendFailure?: AgentSendFailure | null
  /** The turn the chat's stream saw end last (not one read from the log): its reply is announced. */
  liveEndedTurn?: number | null
  /** Sends a failed turn's message again. */
  onRetry?: (text: string) => void
  /** Asks the agent to go on after an interrupt or a stop. */
  onContinue?: () => void
  /** The chat's replaced turns and the conversation it was branched from. */
  chatHistory?: AgentChatHistory
  /** Regenerate a reply: its turn's message again, in place of that turn and those after it. */
  onRegenerate?: (turn: number) => void
  /** Edit and resend a message of the person's, in place of its turn and those after it. */
  onEditMessage?: (turn: number, text: string) => void
  /** Branch into a new chat with the conversation up to a turn. */
  onBranch?: (turn: number) => void
  mentionableDocuments?: AgentMentionableDocument[]
  documentContextPaths?: string[]
  /** The documents added to the chat on purpose (the composer's `attachedDocumentPaths`). */
  attachedDocumentPaths: string[]
  localSources?: AgentLocalSource[]
  onDraftChange: (value: string) => void
  onAddLocalSource?: () => void
  onAddDocumentContext?: (path: string) => void
  onRemoveDocumentContext?: (path: string) => void
  onRemoveLocalSource?: (sourceId: string) => void
  onSend: () => void
  onStop: () => void
  onConfigureModel: () => void
  onHostedAccountConnect?: () => void
  onHostedAccountCancel?: () => void
  onHostedAccountBilling?: () => void
  onModelChange: (value: string) => void
  onOpenArtifact: (path: string) => void
  onReviewModifiedArtifact?: (path: string) => void
  onShellApprovalDecision?: (
    request: AgentShellApprovalRequest,
    decision: AgentShellApprovalDecision,
  ) => void
  onImportFiles?: (files: File[]) => Promise<string[]>
  /** Kition Agent and the agents on this computer, for the composer's agent and model control. */
  agents?: AgentStatus[]
  /** Who answers the session. */
  agentId?: AgentId
  /** The conversation stays with its agent. */
  agentLocked?: boolean
  onAgentChange?: (id: AgentId) => void
  onInstallAgent?: (agent: AgentStatus) => void
  /** The documents open in the workspace's tabs (the @ menu's Open documents). */
  openDocumentPaths?: string[]
  /** Long texts pasted into the composer, sent after the typed message. */
  pastedTexts?: AgentPastedText[]
  onPasteText?: (text: string) => void
  onRemovePastedText?: (id: string) => void
  /** Messages typed while the agent works. */
  queue?: AgentQueuedMessage[]
  /** The queue waits for the person: the last turn was stopped or failed. */
  queueHeld?: boolean
  /** Queues the composer's message; `next` (⌘↩) puts it first. */
  onQueue?: (options: { next: boolean }) => void
  onEditQueued?: (id: string, text: string) => void
  onRemoveQueued?: (id: string) => void
  onSendQueued?: (id: string) => void
  /** `/new` */
  onNewChat?: () => void
  /** `/history` */
  onOpenHistory?: () => void
  /** The external agent answering the session; empty for Kition Agent, which uses the models. */
  externalAgentName?: string
  /** Answers an external agent's permission request. */
  onAgentPermission?: (callId: string, optionId: string) => Promise<void> | void
  /** Active workbench pane the agent sits next to. With the open document, it picks the
   *  empty state's starters: "Summarize this document" makes no sense next to an image gallery. */
  paneContext?: AgentPaneContext
  /** Optional slot rendered after the messages list, before the composer. */
  progressCard?: ReactNode
  /**
   * "Choose how to use AI", while it is asked (the first time, or again from Getting Started): it
   * takes the place of the one action that unblocks the agent.
   */
  aiChoice?: ComponentProps<typeof AgentAiChoice> | null
  /** The AI choice was answered or put off: the composer has the one set-up button, and the empty state a quiet link. */
  aiSetupDeferred?: boolean
}

export function AgentChatPanel({
  session,
  view,
  pendingUserText = '',
  draft,
  busy,
  currentDocumentPath = '',
  modelOptions,
  selectedModelKey,
  needsModelConfig,
  hostedAccountStatus,
  hostedCredits = null,
  sendFailure = null,
  liveEndedTurn = null,
  onRetry,
  onContinue,
  chatHistory,
  onRegenerate,
  onEditMessage,
  onBranch,
  mentionableDocuments = [],
  documentContextPaths = [],
  attachedDocumentPaths,
  localSources = [],
  onDraftChange,
  onAddLocalSource,
  onAddDocumentContext,
  onRemoveDocumentContext,
  onRemoveLocalSource,
  onSend,
  onStop,
  onConfigureModel,
  onHostedAccountConnect,
  onHostedAccountCancel,
  onHostedAccountBilling,
  onModelChange,
  onOpenArtifact,
  onReviewModifiedArtifact,
  onShellApprovalDecision,
  onImportFiles,
  agents = [],
  agentId = 'kition',
  agentLocked = false,
  onAgentChange,
  onInstallAgent,
  openDocumentPaths = [],
  pastedTexts = [],
  onPasteText,
  onRemovePastedText,
  queue = [],
  queueHeld = false,
  onQueue,
  onEditQueued,
  onRemoveQueued,
  onSendQueued,
  onNewChat,
  onOpenHistory,
  externalAgentName = '',
  onAgentPermission,
  paneContext = 'document',
  progressCard,
  aiChoice = null,
  aiSetupDeferred = false,
}: AgentChatPanelProps) {
  const hostedAccountBusy = hostedAccountStatus === 'loading' || hostedAccountStatus === 'connecting'
  const accountAction = hostedAccountAction(hostedAccountStatus)
  const hostedAccountBlocked = Boolean(accountAction?.blocking)
  const hostedAccountCreditsEmpty = hostedAccountStatus === 'credits_empty'
  const canSend = !busy && !hostedAccountBusy && !hostedAccountCreditsEmpty
  const hasMessage = draft.trim().length > 0 || pastedTexts.length > 0
  const composerCanSend = canSend && hasMessage
  const canQueue = busy && hasMessage && Boolean(onQueue)
  // An external agent brings its own model and sign-in.
  const usesModels = !externalAgentName
  const modelConfigMissing = usesModels && needsModelConfig
  const sendComposer = () => { if (composerCanSend && !modelConfigMissing) onSend() }

  const messagesContainerRef = useRef<HTMLDivElement | null>(null)
  const followLatestRef = useRef(true)
  const previousPendingUserTextRef = useRef('')
  // Scrolled up: how tall the conversation was and what it showed when the person left the latest content.
  const leftLatestRef = useRef<{ height: number; mark: AgentContentMark }>({ height: 0, mark: { turns: 0, step: null, textLength: 0 } })
  // Content came in below while scrolled up: Jump to latest shows, and a divider marks the first content not seen.
  const [unseenBelow, setUnseenBelow] = useState(false)
  // The panel's element: the composer's menus draw into it, outside the composer's blurred backdrop.
  const [menuLayer, setMenuLayer] = useState<HTMLDivElement | null>(null)
  const [newContentFrom, setNewContentFrom] = useState<AgentNewContentAnchor | null>(null)

  // A branched chat opens on the conversation it carries.
  const isEmptyChat = !view.turns.length && !pendingUserText && !busy && !sendFailure && !chatHistory?.branch

  useEffect(() => {
    // A new message of the user's always scrolls back to the latest content.
    if (pendingUserText && pendingUserText !== previousPendingUserTextRef.current) {
      followLatestRef.current = true
      setUnseenBelow(false)
      setNewContentFrom(null)
    }
    previousPendingUserTextRef.current = pendingUserText

    const container = messagesContainerRef.current
    if (!container) {
      return
    }
    if (!followLatestRef.current) {
      if (container.scrollHeight > leftLatestRef.current.height) {
        setUnseenBelow(true)
        // The first content not seen stays where it was found while more comes in below it.
        setNewContentFrom((current) => current ?? agentNewContentAnchor(view, leftLatestRef.current.mark))
      }
      return
    }
    // Before the first message there is nothing below to follow: a low window shows the start.
    container.scrollTop = isEmptyChat ? 0 : container.scrollHeight
  }, [busy, isEmptyChat, pendingUserText, view])

  function handleMessagesScroll() {
    const container = messagesContainerRef.current
    if (!container) {
      return
    }
    const distanceFromBottom = container.scrollHeight - container.scrollTop - container.clientHeight
    const following = distanceFromBottom <= 48
    if (!following && followLatestRef.current) {
      leftLatestRef.current = { height: container.scrollHeight, mark: agentContentMark(view) }
    }
    followLatestRef.current = following
    // Back at the latest content: everything has been seen.
    if (following) {
      setUnseenBelow(false)
      setNewContentFrom(null)
    }
  }

  function jumpToLatest() {
    const container = messagesContainerRef.current
    if (!container) {
      return
    }
    followLatestRef.current = true
    setUnseenBelow(false)
    setNewContentFrom(null)
    container.scrollTop = container.scrollHeight
  }

  const { t } = useTranslation('agent')
  const composerRef = useRef<HTMLDivElement | null>(null)
  // ↑ in an empty composer brings back the last message sent.
  const lastPrompt = pendingUserText
    || [...view.turns].reverse().find((turn) => turn.source === 'user' && turn.userText)?.userText
    || ''
  // `/compare`: the latest changes the agent made, one document's.
  const latestChanges = [...view.turns].reverse().map((turn) => agentTurnChanges(turn)).find((changes) => changes.length)?.[0]
  const openChanges = onReviewModifiedArtifact || onOpenArtifact
  const compareLatest = latestChanges ? () => {
    compareAgentChanges(latestChanges, openChanges, t).catch((error: unknown) => {
      notify.error(t('turnChanges.compareFailed'), { description: error instanceof Error ? error.message : String(error) })
    })
  } : undefined

  function handleKeyDown(event: ReactKeyboardEvent<HTMLTextAreaElement>) {
    const nativeEvent = event.nativeEvent as KeyboardEvent
    // Enter that picks an input method's candidate never sends.
    if (nativeEvent.isComposing || nativeEvent.keyCode === 229) {
      return
    }
    if (event.key === 'Escape') {
      if (busy) {
        event.preventDefault()
        onStop()
      }
      return
    }
    if (event.key === 'ArrowUp' && !draft && !pastedTexts.length && lastPrompt) {
      event.preventDefault()
      onDraftChange(lastPrompt)
      const textarea = event.currentTarget
      window.requestAnimationFrame(() => textarea.setSelectionRange(lastPrompt.length, lastPrompt.length))
      return
    }
    if (event.key !== 'Enter') {
      return
    }
    if (event.shiftKey) {
      event.preventDefault()
      event.stopPropagation()
      const textarea = event.currentTarget
      const selectionStart = textarea.selectionStart
      const selectionEnd = textarea.selectionEnd
      const nextDraft = [
        textarea.value.slice(0, selectionStart),
        textarea.value.slice(selectionEnd),
      ].join('\n')
      onDraftChange(nextDraft)
      window.requestAnimationFrame(() => {
        textarea.focus()
        textarea.setSelectionRange(selectionStart + 1, selectionStart + 1)
      })
      return
    }
    event.preventDefault()
    if (busy) {
      // While the agent works: Enter queues, ⌘↩ (Ctrl+Enter) puts the message first.
      if (canQueue) onQueue?.({ next: event.metaKey || event.ctrlKey })
      return
    }
    if (composerCanSend) {
      sendComposer()
    }
  }

  const agentName = usesModels
    ? agents.find((agent) => agent.id === 'kition')?.name ?? 'Kition Agent'
    : externalAgentName
  const emptyDocumentName = paneContext === 'gallery' || !currentDocumentPath ? '' : agentFileName(currentDocumentPath)
  const emptyState = agentEmptyState({
    pane: paneContext,
    document: currentDocumentPath ? agentEmptyDocument(currentDocumentPath, mentionableDocuments, kitStarterKeys) : null,
  }, t)
  // A reply that finishes while the chat is open is announced once; the log itself stays quiet.
  const replyAnnouncement = useAgentReplyAnnouncement({ sessionId: session.id, turns: view.turns, liveEndedTurn, author: agentName })
  const localAgents = agents.filter((agent) => agent.kind !== 'builtin')
  // No model or no sign-in: the AI choice, when it is asked, offers every way to set AI up.
  const showsAiChoice = Boolean(aiChoice) && (modelConfigMissing || hostedAccountBlocked)
  const missingLocalAgents = !showsAiChoice && localAgents.length && localAgents.every((agent) => !agent.installed) ? localAgents : []

  function kitStarterKeys(kit: string): string[] {
    const starters = t(`emptyState.kits.${kit}`, { returnObjects: true }) as unknown
    return starters && typeof starters === 'object' ? Object.keys(starters) : []
  }

  // A starter fills the composer and focuses it, so the message can be edited before it is sent.
  function pickStarter(starter: AgentEmptyStarter) {
    onDraftChange(starter.prompt)
    window.requestAnimationFrame(() => {
      const textarea = composerRef.current?.querySelector<HTMLTextAreaElement>('[data-testid="agent-composer-input"]')
      if (!textarea) return
      textarea.focus()
      textarea.setSelectionRange(textarea.value.length, textarea.value.length)
    })
  }

  return (
    <div ref={setMenuLayer} className={cn('agent-chat-panel', isEmptyChat && 'is-empty')}>
      <div
        ref={messagesContainerRef}
        className={cn('agent-chat-messages', isEmptyChat && 'is-empty')}
        role="log"
        aria-live="off"
        aria-label={t('conversation.label')}
        data-testid="agent-chat-messages"
        onScroll={handleMessagesScroll}
      >
        {isEmptyChat ? (
          <AgentChatEmptyState
            agentId={usesModels ? 'kition' : agentId}
            title={emptyDocumentName
              ? t('emptyState.title.document', { document: emptyDocumentName, agent: agentName })
              : t('emptyState.title.workspace', { agent: agentName })}
            description={emptyState.description}
            starters={emptyState.suggestions}
            onPick={pickStarter}
            missingLocalAgents={missingLocalAgents}
            onInstallAgent={onInstallAgent}
            // No model or no sign-in: a starter would fill a message that cannot be sent, so the
            // one action that unblocks the agent takes the starters' place.
            blocker={showsAiChoice && aiChoice ? (
              <AgentAiChoice {...aiChoice} />
            ) : modelConfigMissing ? (
              <div className="agent-chat-empty-cta">
                <Button size={aiSetupDeferred ? 'sm' : 'md'} variant={aiSetupDeferred ? 'link' : 'primary'}
                  onClick={onConfigureModel}
                  data-testid="agent-empty-configure-model"
                >
                  {t('emptyState.needsModelConfig.label')}
                </Button>
              </div>
            ) : hostedAccountBlocked ? (
              <div className="agent-chat-empty-cta">
                <Button size="md" variant="primary"
                  onClick={accountAction?.run === 'billing'
                    ? onHostedAccountBilling
                    : accountAction?.run === 'cancel'
                      ? onHostedAccountCancel
                      : onHostedAccountConnect}
                  disabled={accountAction?.disabled}
                  data-testid="agent-empty-kition-account"
                >
                  {accountAction ? t(`emptyState.kitionAccount.${accountAction.label}`) : null}
                </Button>
              </div>
            ) : undefined}
          />
        ) : (
          <AgentConversation
            view={view}
            pendingUserText={pendingUserText}
            busy={busy}
            onOpenPath={onOpenArtifact}
            onOpenArtifact={onOpenArtifact}
            onLocatePath={onReviewModifiedArtifact || onOpenArtifact}
            onShellApprovalDecision={onShellApprovalDecision}
            agentName={externalAgentName}
            onAgentPermission={onAgentPermission}
            sendFailure={sendFailure}
            onRetry={onRetry}
            onContinue={onContinue}
            onTopUp={onHostedAccountBilling}
            history={chatHistory}
            onRegenerate={onRegenerate}
            onEditMessage={onEditMessage}
            onBranch={onBranch}
            newContentFrom={newContentFrom}
            replyAuthor={agentName}
          />
        )}
        {unseenBelow && !isEmptyChat ? (
          <div className="agent-chat-jump">
            <Button size="sm" variant="secondary" onClick={jumpToLatest} data-testid="agent-chat-jump-latest">
              <ArrowDown className="size-3.5" aria-hidden="true" />
              {t('chatHistory.jumpToLatest')}
            </Button>
          </div>
        ) : null}
      </div>
      <div className="sr-only" role="status" data-testid="agent-reply-announcer">
        {replyAnnouncement ? <span key={replyAnnouncement.key}>{replyAnnouncement.text}</span> : null}
      </div>
      {progressCard ?? null}
      <AgentMenuLayer.Provider value={menuLayer}>
        <div className="agent-chat-composer" ref={composerRef}>
          {usesModels ? (
            <AgentCreditsBanner
              status={hostedAccountStatus}
              credits={hostedAccountStatus ? hostedCredits : null}
              onTopUp={onHostedAccountBilling}
              onUseOwnKey={onConfigureModel}
            />
          ) : null}
          <AgentChangedFilesCard
            view={view}
            onOpen={onReviewModifiedArtifact || onOpenArtifact}
          />
          {onEditQueued && onRemoveQueued && onSendQueued ? (
            <AgentComposerQueue
              queue={queue}
              busy={busy}
              held={queueHeld}
              onEdit={onEditQueued}
              onRemove={onRemoveQueued}
              onSendNow={onSendQueued}
            />
          ) : null}
          <AgentAiComposer
            busy={busy}
            canSend={composerCanSend}
            canQueue={canQueue}
            onQueue={() => onQueue?.({ next: false })}
            compact
            openDocumentPaths={openDocumentPaths}
            pastedTexts={pastedTexts}
            onPasteText={onPasteText}
            onRemovePastedText={onRemovePastedText}
            agents={agents}
            agentId={usesModels ? 'kition' : agentId}
            agentLocked={agentLocked}
            branched={Boolean(chatHistory?.branch)}
            kitionCredits={usesModels && hostedAccountStatus ? hostedCredits?.balance : undefined}
            onAgentChange={onAgentChange}
            onInstallAgent={onInstallAgent}
            onNewChat={onNewChat}
            onOpenHistory={onOpenHistory}
            onCompare={compareLatest}
            currentDocumentPath={currentDocumentPath}
            documentContextPaths={documentContextPaths}
            attachedDocumentPaths={attachedDocumentPaths}
            draft={draft}
            localSources={localSources}
            mentionableDocuments={mentionableDocuments}
            modelOptions={modelOptions}
            needsModelConfig={modelConfigMissing}
            setupAbove={isEmptyChat && showsAiChoice}
            hostedAccountStatus={usesModels ? hostedAccountStatus : undefined}
            selectedModelKey={selectedModelKey}
            onConfigureModel={onConfigureModel}
            onHostedAccountConnect={onHostedAccountConnect}
            onHostedAccountCancel={onHostedAccountCancel}
            onHostedAccountBilling={onHostedAccountBilling}
            onDraftChange={onDraftChange}
            onAddLocalSource={onAddLocalSource}
            onAddDocumentContext={onAddDocumentContext}
            onImportFiles={onImportFiles}
            onOpenPath={onOpenArtifact}
            onRemoveDocumentContext={onRemoveDocumentContext}
            onRemoveLocalSource={onRemoveLocalSource}
            onKeyDown={handleKeyDown}
            onModelChange={onModelChange}
            onSend={sendComposer}
            onStop={onStop}
          />
        </div>
      </AgentMenuLayer.Provider>
    </div>
  )
}
