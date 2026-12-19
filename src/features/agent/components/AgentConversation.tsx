import { kitIconComponent } from '@/components/KitIcon'
import { kitOwningWorkspacePath } from '@/services/workspaceFormats'
import { useTranslation } from 'react-i18next'
import { ChevronRightIcon as ChevronRight, FileImageIcon as FileImage, FileSpreadsheetIcon as FileSpreadsheet, FileTextIcon as FileText, FileTypeCornerIcon as FileType2, FileVideoCameraIcon as FileVideo2, PresentationIcon as Presentation, Volume2Icon as Volume2, type IconComponent } from '@kition/tessera/icons/react'
import { Fragment } from 'react'
import type { AgentShellApprovalDecision, AgentShellApprovalRequest } from '@/api/agent'
import { InteractiveAgentMarkdown } from './InteractiveAgentMarkdown'
import { PlanCard } from './PlanCard'
import { AgentTurnLog, AgentWorkingLine } from './AgentTurnLog'
import { AgentPermissionCard } from './AgentPermissionCard'
import { AgentShellApprovalCard } from './AgentShellApprovalCard'
import { agentModifiedDocumentPaths } from '../lib/agentEventEffects'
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
import {
  buildAgentRunLogItems, extractAgentToolImageResults, resolveAgentTimelineLocale,
  type AgentToolImageResult,
} from '../lib/agentTimeline'
import { buildAgentTurnSummary } from '../lib/agentTurnSummary'

const IMAGE_PATH = /\.(?:png|jpe?g|webp|gif|avif)$/i

/** The files the session's turns changed, with the name each delivery gave them. */
export function AgentChangedFilesCard({
  view,
  onOpen,
}: {
  view: AgentSessionView
  onOpen: (path: string) => void
}) {
  const { t } = useTranslation('agent')
  const paths = Array.from(agentModifiedDocumentPaths(view.turns.flatMap((turn) => turn.toolRuns)))
  if (!paths.length) {
    return null
  }

  const deliverables = view.turns.flatMap((turn) => turn.deliverables)
  const resolveName = (path: string) =>
    deliverables.find((file) => file.path === path)?.description || path.split('/').pop() || path

  return (
    <details className="agent-changed-files">
      <summary className="agent-changed-files-head">
        <FileText className="size-3.5" />
        <span className="min-w-0 flex-1">{t('results.modifiedFiles', { count: paths.length })}</span>
        <ChevronRight className="agent-changed-files-chevron size-4 shrink-0" />
      </summary>
      <div className="agent-changed-files-list">
        {paths.map((path) => {
          const FileIcon = resolveAgentArtifactIcon(path)
          return (
            <button
              key={path}
              type="button"
              className="agent-changed-file"
              onClick={() => onOpen(path)}
              title={path}
              aria-label={t('results.viewChanges', { name: resolveName(path) })}
            >
              <FileIcon className="size-4 shrink-0" />
              <span className="agent-changed-file-name">{resolveName(path)}</span>
              <span className="agent-changed-file-action">{t('results.view')}</span>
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
  onShellApprovalDecision,
  agentName = '',
  onAgentPermission,
}: {
  view: AgentSessionView
  /** The external agent answering the session, named on its permission requests. */
  agentName?: string
  /** Answers an external agent's permission request. */
  onAgentPermission?: (callId: string, optionId: string) => Promise<void> | void
  /** The visible message just sent, until its turn is logged. */
  pendingUserText?: string
  busy: boolean
  onOpenPath: (path: string) => void
  onOpenArtifact: (path: string) => void
  onShellApprovalDecision?: (
    request: AgentShellApprovalRequest,
    decision: AgentShellApprovalDecision,
  ) => void
}) {
  const { i18n } = useTranslation('agent')
  const shellApprovalRequest = approvalRequestOf(view)
  const agentQuestion = pendingAgentQuestionOf(view)
  const lastTurn = view.turns.at(-1)
  // A send whose turn has not started yet still shows that the agent is working.
  const waiting = busy && (!lastTurn || Boolean(lastTurn.end) || Boolean(pendingUserText))

  return (
    <>
      {view.turns.map((turn, turnIndex) => {
        const isActiveTurn = turnIndex === view.turns.length - 1
        const turnBusy = isActiveTurn && busy && !turn.end && !pendingUserText
        const live = isActiveTurn && view.live?.turn === turn.turn ? view.live : null
        return (
          <Fragment key={`turn-${turn.turn}`}>
            {turn.source === 'user' && turn.userText ? (
              <AgentMessageBubble role="user" content={turn.userText} onOpenPath={onOpenPath} />
            ) : null}
            <AgentInlineActivity
              turn={turn}
              live={live}
              busy={turnBusy}
              onOpenArtifact={onOpenArtifact}
              shellApprovalRequest={isActiveTurn ? shellApprovalRequest : null}
              onShellApprovalDecision={isActiveTurn ? onShellApprovalDecision : undefined}
            />
            {turn.reply ? <AgentMessageBubble role="assistant" content={turn.reply} onOpenPath={onOpenPath} /> : null}
            {!turn.reply && turn.partialReply && !live?.text ? (
              <AgentMessageBubble role="assistant" content={turn.partialReply} onOpenPath={onOpenPath} />
            ) : null}
            {live?.text ? <AgentStreamingMessageBubble content={live.text} /> : null}
          </Fragment>
        )
      })}
      {agentQuestion ? (
        <AgentPermissionCard approval={agentQuestion} agentName={agentName} onAnswer={onAgentPermission} />
      ) : null}
      {pendingUserText ? <AgentMessageBubble role="user" content={pendingUserText} onOpenPath={onOpenPath} /> : null}
      {waiting ? (
        <div className="agent-inline-activity">
          <AgentWorkingLine locale={resolveAgentTimelineLocale(i18n.resolvedLanguage)} />
        </div>
      ) : null}
    </>
  )
}

function AgentInlineActivity({
  turn,
  live,
  busy,
  onOpenArtifact,
  shellApprovalRequest,
  onShellApprovalDecision,
}: {
  turn: AgentTurnView
  live: AgentLiveAttempt | null
  busy: boolean
  onOpenArtifact: (path: string) => void
  shellApprovalRequest?: AgentShellApprovalRequest | null
  onShellApprovalDecision?: (
    request: AgentShellApprovalRequest,
    decision: AgentShellApprovalDecision,
  ) => void
}) {
  const { settings } = useDesktopSettings()
  const { t, i18n } = useTranslation('agent')
  const locale = resolveAgentTimelineLocale(i18n.resolvedLanguage || settings.general.language)
  const runLogItems = buildAgentRunLogItems({
    turn,
    live,
    busy,
    debug: settings.general.debug,
    locale,
  })
  const summary = buildAgentTurnSummary({ turn, items: runLogItems, busy, locale })
  // A turn that only answered still says how long it thought; a turn with nothing to show has no line.
  const showsLog = busy || summary.steps.length > 0 || Boolean(summary.outcome) || Boolean(turn.reply || turn.partialReply || live?.text)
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

  if (!showsLog && !turn.todos && !shellApprovalRequest && !imageTools.length && !deliverables.length) {
    return null
  }

  return (
    <div className="agent-inline-activity">
      {showsLog ? <AgentTurnLog summary={summary} locale={locale} /> : null}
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
            const ArtifactIcon = resolveAgentArtifactIcon(file.path)
            const isModified = modifiedPaths.has(file.path)
            return (
              <button
                key={`${file.callId}-${file.path}`}
                type="button"
                className={cn('agent-artifact', isModified && 'is-modified')}
                onClick={() => onOpenArtifact(file.path)}
                title={isModified ? t('results.modifiedArtifact', { path: file.path }) : file.path}
              >
                {isModified ? <span className="agent-artifact-at">@</span> : null}
                <ArtifactIcon className="size-4" />
                <span>{file.path}</span>
              </button>
            )
          })}
        </div>
      ) : null}
    </div>
  )
}

function AgentMessageBubble({
  role,
  content,
  onOpenPath,
}: {
  role: 'user' | 'assistant'
  content: string
  onOpenPath: (path: string) => void
}) {
  const isUser = role === 'user'
  return (
    <div
      className={cn('agent-message', isUser ? 'is-user' : 'is-assistant')}
      data-role={isUser ? 'user' : 'assistant'}
    >
      {isUser ? (
        <div className="agent-message-content whitespace-pre-wrap">
          {renderAgentUserMessageContent(content)}
        </div>
      ) : (
        <InteractiveAgentMarkdown
          className="agent-message-content"
          content={content}
          onOpenPath={onOpenPath}
        />
      )}
    </div>
  )
}

function AgentStreamingMessageBubble({ content }: { content: string }) {
  return (
    <div className="agent-message is-assistant is-streaming" data-role="assistant">
      <InteractiveAgentMarkdown
        className="agent-message-content"
        content={content}
      />
    </div>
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

function resolveAgentArtifactIcon(path: string): IconComponent {
  const lowerPath = path.toLowerCase()
  // A file only a kit knows shows the kit's icon.
  const kit = kitOwningWorkspacePath(path)
  if (kit) {
    return kitIconComponent(kit.name, { small: true })
  }
  if (/\.(xlsx|xls|csv|tsv)$/i.test(lowerPath)) {
    return FileSpreadsheet
  }
  if (/\.docx$/i.test(lowerPath)) {
    return FileType2
  }
  if (/\.(pptx|ppt)$/i.test(lowerPath)) {
    return Presentation
  }
  if (/\.(png|jpe?g|gif|webp|svg)$/i.test(lowerPath)) {
    return FileImage
  }
  if (/\.(mp4|mov|webm)$/i.test(lowerPath)) {
    return FileVideo2
  }
  if (/\.(mp3|wav|m4a)$/i.test(lowerPath)) {
    return Volume2
  }
  return FileText
}
