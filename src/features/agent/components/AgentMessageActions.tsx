import { GitBranchIcon as GitBranch, PencilIcon as Pencil, RefreshCwIcon as RefreshCw } from '@kition/tessera/icons/react'
import { useState, type KeyboardEvent as ReactKeyboardEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { Button, IconButton, Textarea } from '@kition/tessera/ui'
import { AgentCopyButton } from './AgentCopyButton'

/** The actions under a reply: Copy, Regenerate and Branch into a new chat from here. */
export function AgentReplyActions({ text, disabled, onRegenerate, onBranch }: {
  text: string
  /** The agent is working: only Copy runs. */
  disabled: boolean
  onRegenerate?: () => void
  onBranch?: () => void
}) {
  const { t } = useTranslation('agent')
  return (
    <div className="agent-message-actions" role="toolbar" aria-label={t('messageActions.replyActions')}>
      <AgentCopyButton text={() => text} label={t('messageActions.copy')} testId="agent-message-copy" />
      {onRegenerate ? (
        <IconButton
          icon={RefreshCw}
          label={t('messageActions.regenerate')}
          size="2xs"
          disabled={disabled}
          onClick={onRegenerate}
          data-testid="agent-message-regenerate"
        />
      ) : null}
      {onBranch ? (
        <IconButton
          icon={GitBranch}
          label={t('messageActions.branch')}
          size="2xs"
          disabled={disabled}
          onClick={onBranch}
          data-testid="agent-message-branch"
        />
      ) : null}
    </div>
  )
}

/** The actions under a message of the person's: Copy, and Edit, which opens the editor in its place. */
export function AgentUserMessageActions({ text, disabled, onEdit, turn }: {
  text: string
  disabled: boolean
  onEdit?: () => void
  /** The message's turn, so focus can come back to its Edit after a cancel. */
  turn: number
}) {
  const { t } = useTranslation('agent')
  return (
    <div className="agent-message-actions" role="toolbar" aria-label={t('messageActions.messageActions')}>
      <AgentCopyButton text={() => text} label={t('messageActions.copy')} testId="agent-message-copy" />
      {onEdit ? (
        <IconButton
          icon={Pencil}
          label={t('messageActions.edit')}
          size="2xs"
          disabled={disabled}
          onClick={onEdit}
          data-edit-turn={turn}
          data-testid="agent-message-edit"
        />
      ) : null}
    </div>
  )
}

/**
 * A message of the person's being edited: Send replaces it and every turn after it, which fold into "Replaced";
 * Enter sends, Shift+Enter starts a new line, Esc cancels.
 */
export function AgentMessageEditor({ initial, disabled, onSend, onCancel }: {
  initial: string
  disabled: boolean
  onSend: (text: string) => void
  onCancel: () => void
}) {
  const { t } = useTranslation('agent')
  const [text, setText] = useState(initial)
  const canSend = !disabled && Boolean(text.trim())
  const send = () => { if (canSend) onSend(text) }
  const handleKeyDown = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    const nativeEvent = event.nativeEvent as KeyboardEvent
    if (nativeEvent.isComposing || nativeEvent.keyCode === 229) return
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      send()
    } else if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      onCancel()
    }
  }
  return (
    <div className="agent-message is-user is-editing">
      <div className="agent-message-editor" data-testid="agent-message-editor">
        <Textarea
          className="agent-message-editor-input"
          value={text}
          autoFocus
          aria-label={t('messageActions.editLabel')}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={handleKeyDown}
        />
        <p className="agent-message-editor-note">{t('messageActions.editNote')}</p>
        <div className="agent-message-editor-buttons">
          <Button size="xs" variant="ghost" onClick={onCancel} data-testid="agent-message-edit-cancel">
            {t('messageActions.cancel')}
          </Button>
          <Button size="xs" variant="primary" disabled={!canSend} onClick={send} data-testid="agent-message-edit-send">
            {t('messageActions.send')}
          </Button>
        </div>
      </div>
    </div>
  )
}
