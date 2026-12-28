import { useTranslation } from 'react-i18next'
import { getCurrentLocale } from '@/i18n'
import { ChevronRightIcon as ChevronRight, FileTextIcon as FileText } from '@kition/tessera/icons/react'
import { createContext, Fragment, useContext, useState, type ReactNode } from 'react'
import { Divider } from '@kition/tessera/ui'
import type { KitView } from '@kition/sdk/protocol'
import type { AgentShellApprovalDecision, AgentShellApprovalRequest } from '@/api/agent'
import { revealInKit } from '@/features/kits/public'
import { InteractiveAgentMarkdown } from './InteractiveAgentMarkdown'
import { PlanCard } from './PlanCard'
import { AgentTurnLog, AgentWorkingLine } from './AgentTurnLog'
import { AgentPermissionCard } from './AgentPermissionCard'
import { AgentShellApprovalCard } from './AgentShellApprovalCard'
import { agentModifiedDocumentPaths } from '../lib/agentEventEffects'
import { agentSessionChangedPaths, agentTurnChanges, type AgentDocumentChanges } from '../lib/agentTurnChanges'
import { AgentTurnChanges, locateAgentChanges } from './AgentTurnChanges'
import { agentDocumentIcon, agentFileName } from './agentDocumentIcon'
import {
  pendingAgentQuestionOf,
  pendingApprovalOf,
  type AgentLiveAttempt,
  type AgentSessionView,
  type AgentTurnView,
} from '../lib/agentSessionView'
import { useDesktopSettings } from '@/features/settings/hooks/useDesktopSettings'
import { stripAgentDocumentMentions } from '../lib/documentMentions'
import { cn } from '@/lib/cn'
import { resolveAgentImageURL, resolveAgentImageWorkspacePath } from '@/services/workspaceFiles'
import { buildAgentRunLogItems, extractAgentToolImageResults, type AgentToolImageResult } from '../lib/agentTimeline'
import { buildAgentTurnSummary } from '../lib/agentTurnSummary'
import { agentSendError, agentTurnError, type AgentSendFailure } from '../lib/agentTurnError'
import { AgentTurnErrorCard } from './AgentTurnErrorCard'
import { AgentMessageEditor, AgentReplyActions, AgentUserMessageActions } from './AgentMessageActions'
import { agentConversationParts, type AgentChatHistory, type AgentTranscriptMessage } from '../lib/agentChatHistory'
import type { AgentNewContentAnchor } from '../lib/agentNewContent'
import { resolveLocale } from '@/i18n/types'

const IMAGE_PATH = /\.(?:png|jpe?g|webp|gif|avif)$/i

/** Who wrote the replies of the conversation, for each reply's accessible name. */
const ReplyAuthor = createContext('')

/**
 * The session bar above the composer: how many documents the chat changed, opening to each of them; a document
 * opens where its last turn changed it. The changes of each turn are in the card under that turn.
 */
export function AgentChangedFilesCard({
  view,
  onOpen,
}: {
  view: AgentSessionView
  onOpen: (path: string) => void
}) {
  const { t } = useTranslation('agent')
  const paths = agentSessionChangedPaths(view.turns)
  if (!paths.length) {
    return null
  }

  const deliverables = view.turns.flatMap((turn) => turn.deliverables)
  const resolveName = (path: string) =>
    deliverables.find((file) => file.path === path)?.description || agentFileName(path)
  const lastChanges = (path: string) =>
    view.turns.flatMap((turn) => agentTurnChanges(turn)).filter((changes) => changes.path === path).at(-1)

  return (
    <details className="agent-changed-files">
      <summary className="agent-changed-files-head">
        <FileText className="size-3.5" aria-hidden="true" />
        <span className="min-w-0 flex-1">{t('turnChanges.session', { count: paths.length })}</span>
        <ChevronRight className="agent-changed-files-chevron size-4 shrink-0" aria-hidden="true" />
      </summary>
      <div className="agent-changed-files-list">
        {paths.map((path) => {
          const FileIcon = agentDocumentIcon(path)
          return (
            <button
              key={path}
              type="button"
              className="agent-changed-file"
              onClick={() => locateAgentChanges(lastChanges(path) ?? { path }, onOpen)}
              title={path}
              aria-label={t('turnChanges.locateLabel', { name: resolveName(path) })}
            >
              <FileIcon className="size-4 shrink-0" aria-hidden="true" />
              <span className="agent-changed-file-name">{resolveName(path)}</span>
              <span className="agent-changed-file-action">{t('turnChanges.locate')}</span>
            </button>
          )
        })}
      </div>
    </details>
  )
}

/** The paused command of the session, for the approval card. */
function approvalRequestOf(view: AgentSessionView): AgentShellApprovalRequest | null {
  const approval = pendingApprovalOf(view)
  return approval?.request ? { ...approval.request, call_id: approval.callId } : null
}

export function AgentConversation({
  view,
  pendingUserText = '',
  busy,
  onOpenPath,
  onOpenArtifact,
  onLocatePath = onOpenPath,
  onShellApprovalDecision,
  agentName = '',
  onAgentPermission,
  sendFailure = null,
  onRetry,
  onContinue,
  onTopUp,
  history,
  onRegenerate,
  onEditMessage,
  onBranch,
  newContentFrom = null,
  replyAuthor = '',
}: {
  view: AgentSessionView
  /** The agent answering, named on each of its replies for a screen reader ("Kition Agent"). */
  replyAuthor?: string
  /** The first content that came in while the person was scrolled up: a "New messages" divider goes before it. */
  newContentFrom?: AgentNewContentAnchor | null
  /** The chat's replaced turns and the conversation it was branched from. */
  history?: AgentChatHistory
  /** Regenerate: sends turn `turn`'s message again in place of that turn and those after it. */
  onRegenerate?: (turn: number) => void
  /** Edit and resend: `text` in place of turn `turn` and those after it. */
  onEditMessage?: (turn: number, text: string) => void
  /** Branch into a new chat with the conversation up to turn `turn`. */
  onBranch?: (turn: number) => void
  /** The latest send of the session, when it failed before its turn ended in the log. */
  sendFailure?: AgentSendFailure | null
  /** Sends the latest turn's message again (`text` is the message as logged). */
  onRetry?: (text: string) => void
  /** Asks the agent to go on after an interrupt or a stop. */
  onContinue?: () => void
  /** Opens the top-up page, for a turn that ran out of credits. */
  onTopUp?: () => void
  /** The external agent answering the session, named on its permission requests and on each turn's line. */
  agentName?: string
  /** Answers an external agent's permission request. */
  onAgentPermission?: (callId: string, optionId: string) => Promise<void> | void
  /** The visible message just sent, until its turn is logged. */
  pendingUserText?: string
  busy: boolean
  onOpenPath: (path: string) => void
  onOpenArtifact: (path: string) => void
  /** Opens a document the agent changed, where it changed it (Locate). */
  onLocatePath?: (path: string) => void
  onShellApprovalDecision?: (
    request: AgentShellApprovalRequest,
    decision: AgentShellApprovalDecision,
  ) => void
}) {
  // Renders again on a change of language. The language is the one the window shows: i18next's
  // resolvedLanguage stays en-US for a session that started in another language.
  const { t } = useTranslation('agent')
  const locale = resolveLocale(getCurrentLocale())
  const shellApprovalRequest = approvalRequestOf(view)
  const agentQuestion = pendingAgentQuestionOf(view)
  const lastTurn = view.turns.at(-1)
  // A send whose turn has not started yet still shows that the agent is working.
  const waiting = busy && (!lastTurn || Boolean(lastTurn.end) || Boolean(pendingUserText))
  // A send that failed before its turn started has its own card at the end.
  const looseFailure = sendFailure && sendFailure.turn === null && !busy ? sendFailure : null
  const [editingTurn, setEditingTurn] = useState<number | null>(null)

  return (
    <ReplyAuthor.Provider value={replyAuthor || t('conversation.agent')}>
      {history?.branch ? <AgentBranchOrigin title={history.branch.title} transcript={history.branch.transcript} /> : null}
      {agentConversationParts(view.turns, history).map((part) => {
        if (part.kind === 'replaced') {
          return <AgentReplacedTurns key={`replaced-${part.turns[0].turn}`} turns={part.turns} />
        }
        const { turn, index: turnIndex } = part
        const isActiveTurn = turnIndex === view.turns.length - 1
        const turnBusy = isActiveTurn && busy && !turn.end && !pendingUserText
        const live = isActiveTurn && view.live?.turn === turn.turn ? view.live : null
        const changes = agentTurnChanges(turn)
        // A document the reply names opens at the place its link names, or where this turn changed it.
        const openFromReply = (path: string, view?: KitView) => {
          const changed = changes.find((each) => each.path === path)
          if (view) {
            revealInKit(path, view)
            onLocatePath(path)
          } else if (changed) locateAgentChanges(changed, onLocatePath)
          else onOpenPath(path)
        }
        const fromUser = turn.source === 'user' && Boolean(turn.userText)
        // The divider in this turn's reply: from about which character the person has not seen it.
        const unseenFrom = newContentFrom?.turn === turn.turn ? newContentFrom.offset : null
        const replyActions = (text: string) => (
          <AgentReplyActions
            text={text}
            disabled={busy}
            onRegenerate={onRegenerate && fromUser ? () => onRegenerate(turn.turn) : undefined}
            onBranch={onBranch ? () => onBranch(turn.turn) : undefined}
          />
        )
        return (
          <Fragment key={`turn-${turn.turn}`}>
            {newContentFrom?.turn === turn.turn && newContentFrom.offset === null ? <AgentNewMessagesDivider /> : null}
            {fromUser && editingTurn === turn.turn && onEditMessage ? (
              <AgentMessageEditor
                initial={turn.userText}
                disabled={busy}
                onCancel={() => {
                  setEditingTurn(null)
                  // Focus goes back to the message's Edit.
                  window.requestAnimationFrame(() => {
                    document.querySelector<HTMLButtonElement>(`[data-edit-turn="${turn.turn}"]`)?.focus()
                  })
                }}
                onSend={(text) => {
                  setEditingTurn(null)
                  onEditMessage(turn.turn, text)
                }}
              />
            ) : fromUser ? (
              <AgentMessageBubble
                role="user"
                content={turn.userText}
                onOpenPath={onOpenPath}
                latest={isActiveTurn}
                actions={(
                  <AgentUserMessageActions
                    text={stripAgentDocumentMentions(turn.userText)}
                    disabled={busy}
                    turn={turn.turn}
                    onEdit={onEditMessage ? () => setEditingTurn(turn.turn) : undefined}
                  />
                )}
              />
            ) : null}
            <AgentInlineActivity
              turn={turn}
              live={live}
              busy={turnBusy}
              latest={isActiveTurn && !busy && !looseFailure}
              sendFailure={isActiveTurn ? sendFailure : null}
              onRetry={onRetry}
              onContinue={onContinue}
              onTopUp={onTopUp}
              onOpenArtifact={onOpenArtifact}
              changes={changes}
              onLocatePath={onLocatePath}
              shellApprovalRequest={isActiveTurn ? shellApprovalRequest : null}
              onShellApprovalDecision={isActiveTurn ? onShellApprovalDecision : undefined}
              agentName={agentName}
            />
            {turn.reply ? (
              <AgentMessageBubble
                role="assistant"
                content={turn.reply}
                onOpenPath={openFromReply}
                latest={isActiveTurn}
                actions={turnBusy ? undefined : replyActions(turn.reply)}
                unseenFrom={live?.text ? null : unseenFrom}
              />
            ) : null}
            {!turn.reply && turn.partialReply && !live?.text ? (
              <AgentMessageBubble
                role="assistant"
                content={turn.partialReply}
                onOpenPath={openFromReply}
                latest={isActiveTurn}
                actions={turnBusy ? undefined : replyActions(turn.partialReply)}
                unseenFrom={unseenFrom}
              />
            ) : null}
            {live?.text ? <AgentStreamingMessageBubble content={live.text} unseenFrom={unseenFrom} /> : null}
          </Fragment>
        )
      })}
      {agentQuestion ? (
        <AgentPermissionCard approval={agentQuestion} agentName={agentName} onAnswer={onAgentPermission} />
      ) : null}
      {pendingUserText ? <AgentMessageBubble role="user" content={pendingUserText} onOpenPath={onOpenPath} /> : null}
      {looseFailure ? (
        <>
          {looseFailure.content ? <AgentMessageBubble role="user" content={looseFailure.content} onOpenPath={onOpenPath} /> : null}
          <div className="agent-inline-activity">
            <div className="agent-run-log is-failed">
              <AgentTurnErrorCard
                error={agentSendError(looseFailure, locale)}
                locale={locale}
                announce
                onRetry={onRetry && looseFailure.content ? () => onRetry(looseFailure.content) : undefined}
                onTopUp={onTopUp}
              />
            </div>
          </div>
        </>
      ) : null}
      {waiting ? (
        <div className="agent-inline-activity">
          <AgentWorkingLine locale={locale} />
        </div>
      ) : null}
    </ReplyAuthor.Provider>
  )
}

function AgentInlineActivity({
  turn,
  live,
  busy,
  agentName,
  onOpenArtifact,
  changes,
  onLocatePath,
  shellApprovalRequest,
  onShellApprovalDecision,
  latest,
  sendFailure,
  onRetry,
  onContinue,
  onTopUp,
}: {
  turn: AgentTurnView
  live: AgentLiveAttempt | null
  busy: boolean
  /** The agent on this computer that answered, named on the turn's line; empty for Kition Agent. */
  agentName: string
  /** The session's latest turn, with nothing running: it offers Retry and Continue. */
  latest: boolean
  sendFailure: AgentSendFailure | null
  onRetry?: (text: string) => void
  onContinue?: () => void
  onTopUp?: () => void
  onOpenArtifact: (path: string) => void
  /** The documents the turn changed. */
  changes: AgentDocumentChanges[]
  onLocatePath: (path: string) => void
  shellApprovalRequest?: AgentShellApprovalRequest | null
  onShellApprovalDecision?: (
    request: AgentShellApprovalRequest,
    decision: AgentShellApprovalDecision,
  ) => void
}) {
  const { settings } = useDesktopSettings()
  const { t } = useTranslation('agent')
  const locale = resolveLocale(getCurrentLocale())
  const runLogItems = buildAgentRunLogItems({
    turn,
    live,
    busy,
    debug: settings.general.debug,
    locale,
  })
  const summary = buildAgentTurnSummary({ turn, items: runLogItems, busy, locale, agent: agentName })
  const error = busy ? null : agentTurnError({ turn, changes, failure: sendFailure, locale })
  const retryText = turn.source === 'user' ? turn.userText : ''
  // A turn that only answered still says how long it thought; a turn with nothing to show has no line.
  const showsLog = busy || summary.steps.length > 0 || Boolean(summary.outcome) || Boolean(error) || Boolean(turn.reply || turn.partialReply || live?.text)
  const modifiedPaths = agentModifiedDocumentPaths(turn.toolRuns)
  const shownImages = new Set<string>()
  const imageTools = turn.toolRuns
    .map((run) => ({ id: run.callId, images: extractAgentToolImageResults(run.output).filter((image) => {
      if (shownImages.has(image.url)) return false
      shownImages.add(image.url)
      return true
    }) }))
    .filter((entry) => entry.images.length > 0)
  const deliverables = turn.deliverables
  const deliveredImages = deliverables
    .filter((file) => IMAGE_PATH.test(file.path) && !shownImages.has(file.path))
    .map((file) => ({ url: file.path, title: file.description }))

  // The card shows once the turn stopped writing: Undo of a turn still running would race its writes.
  const shownChanges = busy ? [] : changes
  if (!showsLog && !turn.todos && !shellApprovalRequest && !imageTools.length && !deliverables.length && !shownChanges.length) {
    return null
  }

  return (
    <div className="agent-inline-activity">
      {showsLog ? (
        <AgentTurnLog
          summary={summary}
          locale={locale}
          error={error}
          announceError={latest}
          onRetry={latest && onRetry && retryText ? () => onRetry(retryText) : undefined}
          onContinue={latest ? onContinue : undefined}
          onTopUp={onTopUp}
        />
      ) : null}
      <AgentTurnChanges changes={shownChanges} locale={locale} onOpen={onLocatePath} />
      {turn.todos ? (
        <PlanCard snapshot={{
          explanation: turn.todos.explanation,
          plan: turn.todos.items.map((item) => ({ step: item.content, status: item.status })),
        }} />
      ) : null}
      {shellApprovalRequest ? (
        <AgentShellApprovalCard
          request={shellApprovalRequest}
          busy={busy}
          onDecision={onShellApprovalDecision}
        />
      ) : null}
      <AgentToolImageStrip images={deliveredImages} onOpenArtifact={onOpenArtifact} />
      {imageTools.map((entry) => (
        <AgentToolImageStrip key={`images-${entry.id}`} images={entry.images} onOpenArtifact={onOpenArtifact} />
      ))}
      {deliverables.length ? (
        <div className="agent-artifacts is-inline">
          {deliverables.map((file) => {
            const ArtifactIcon = agentDocumentIcon(file.path)
            const isModified = modifiedPaths.has(file.path)
            return (
              <button
                key={`${file.callId}-${file.path}`}
                type="button"
                className={cn('agent-artifact', isModified && 'is-modified')}
                onClick={() => onOpenArtifact(file.path)}
                title={isModified ? t('results.modifiedArtifact', { path: file.path }) : file.path}
              >
                <ArtifactIcon className="size-4" aria-hidden="true" />
                <span>{agentFileName(file.path)}</span>
              </button>
            )
          })}
        </div>
      ) : null}
    </div>
  )
}

/** "New messages": where the content the person has not seen yet starts. */
function AgentNewMessagesDivider() {
  const { t } = useTranslation('agent')
  return (
    <div className="agent-chat-new-divider" data-testid="agent-chat-new-messages">
      <Divider>{t('chatHistory.newMessages')}</Divider>
    </div>
  )
}

/**
 * A reply's Markdown, with the "New messages" divider before its first block not seen when `unseenFrom` (the
 * characters seen) says where; before the whole reply when none of it was seen.
 */
function AgentReplyContent({
  content,
  unseenFrom,
  onOpenPath,
  streaming = false,
}: {
  content: string
  unseenFrom: number | null
  onOpenPath?: (path: string, view?: KitView) => void
  streaming?: boolean
}) {
  return (
    <InteractiveAgentMarkdown
      className="agent-message-content"
      content={content}
      onOpenPath={onOpenPath}
      streaming={streaming}
      unseen={unseenFrom === null ? null : { seen: unseenFrom, divider: <AgentNewMessagesDivider /> }}
    />
  )
}

function AgentMessageBubble({
  role,
  content,
  onOpenPath,
  actions,
  latest = false,
  unseenFrom = null,
}: {
  role: 'user' | 'assistant'
  content: string
  onOpenPath?: (path: string, view?: KitView) => void
  /** The message's actions; always shown on the latest turn, on hover or focus on older ones. */
  actions?: ReactNode
  latest?: boolean
  /** A reply the person scrolled away from while it came: how many of its characters they had seen. */
  unseenFrom?: number | null
}) {
  const { t } = useTranslation('agent')
  const author = useContext(ReplyAuthor)
  const isUser = role === 'user'
  return (
    <div
      className={cn('agent-message', isUser ? 'is-user' : 'is-assistant', latest && 'is-latest')}
      data-role={isUser ? 'user' : 'assistant'}
      role="article"
      aria-label={isUser ? t('conversation.you') : author}
    >
      {isUser ? (
        <div className="agent-message-content whitespace-pre-wrap">
          {renderAgentUserMessageContent(content)}
        </div>
      ) : (
        <AgentReplyContent content={content} unseenFrom={unseenFrom} onOpenPath={onOpenPath} />
      )}
      {actions}
    </div>
  )
}

function AgentStreamingMessageBubble({ content, unseenFrom }: { content: string; unseenFrom: number | null }) {
  const author = useContext(ReplyAuthor)
  return (
    <div className="agent-message is-assistant is-streaming" data-role="assistant" role="article" aria-label={author} aria-busy="true">
      <AgentReplyContent content={content} unseenFrom={unseenFrom} streaming />
    </div>
  )
}

/** Turns an edited or regenerated message replaced, folded where they were. */
function AgentReplacedTurns({ turns }: { turns: AgentTurnView[] }) {
  const { t } = useTranslation('agent')
  return (
    <details className="agent-replaced" data-testid="agent-replaced">
      <summary className="agent-replaced-head">
        <ChevronRight className="agent-replaced-chevron size-3.5 shrink-0" aria-hidden="true" />
        <span>{t('messageActions.replaced', { count: turns.length })}</span>
      </summary>
      <div className="agent-replaced-body">
        {turns.map((turn) => (
          <Fragment key={`replaced-turn-${turn.turn}`}>
            {turn.source === 'user' && turn.userText ? <AgentMessageBubble role="user" content={turn.userText} /> : null}
            {turn.reply || turn.partialReply ? (
              <AgentMessageBubble role="assistant" content={turn.reply || turn.partialReply || ''} />
            ) : null}
          </Fragment>
        ))}
      </div>
    </details>
  )
}

/** The head of a branched chat: where it came from, the conversation it carries, and how that reaches the agent. */
function AgentBranchOrigin({ title, transcript }: { title: string; transcript: AgentTranscriptMessage[] }) {
  const { t } = useTranslation('agent')
  return (
    <details className="agent-branch-origin" data-testid="agent-branch-origin" open>
      <summary className="agent-replaced-head">
        <ChevronRight className="agent-replaced-chevron size-3.5 shrink-0" aria-hidden="true" />
        <span>
          {title ? t('messageActions.branchedFrom', { title }) : t('messageActions.branchedFromUntitled')}
          {' · '}
          {t('messageActions.branchMessages', { count: transcript.length })}
        </span>
      </summary>
      <p className="agent-branch-origin-note">{t('messageActions.branchNote')}</p>
      <div className="agent-replaced-body">
        {transcript.map((message, index) => (
          <AgentMessageBubble key={index} role={message.role} content={message.text} />
        ))}
      </div>
    </details>
  )
}

function renderAgentUserMessageContent(
  content: string,
) {
  const visibleContent = stripAgentDocumentMentions(content)
  return visibleContent ? <span>{visibleContent}</span> : null
}

function AgentToolImageStrip({ images, onOpenArtifact }: {
  images: AgentToolImageResult[]
  onOpenArtifact: (path: string) => void
}) {
  const { t } = useTranslation('agent')
  if (!images.length) return null
  return (
    <div className="agent-tool-image-strip">
      {images.slice(0, 6).map((image, index) => {
        const previewURL = resolveAgentImageURL(image.preview_url || image.thumb_url || image.url)
        const workspacePath = resolveAgentImageWorkspacePath(image.url)
        const href = resolveAgentImageURL(image.page_url || image.url)
        const title = image.title || image.alt || image.source || image.url
        const content = <>
          <img src={previewURL} alt={image.alt || image.title || t('results.imageResult')} loading="lazy" />
          {image.source ? <span>{image.source}</span> : null}
        </>
        return workspacePath ? (
          <button
            key={`${image.url}-${index}`}
            type="button"
            className="agent-tool-image-thumb p-0 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            title={title}
            onClick={() => onOpenArtifact(workspacePath)}
          >
            {content}
          </button>
        ) : (
          <a
            key={`${image.url}-${index}`}
            href={href}
            target="_blank"
            rel="noreferrer"
            className="agent-tool-image-thumb"
            title={title}
          >
            {content}
          </a>
        )
      })}
    </div>
  )
}
