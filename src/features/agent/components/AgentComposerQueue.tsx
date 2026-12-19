import { ArrowUpIcon as ArrowUp, PencilIcon as Pencil, TrashIcon as Trash } from '@kition/tessera/icons/react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { IconButton, Textarea } from '@kition/tessera/ui'
import type { AgentQueuedMessage } from '../lib/agentMessageQueue'
import { stripAgentDocumentMentions } from '../lib/documentMentions'

/**
 * The messages typed while the agent works, above the composer: "2 queued". Each can be edited or
 * removed; while the agent is not working (its turn was stopped or failed) each can be sent now.
 */
export function AgentComposerQueue({ queue, busy, held, onEdit, onRemove, onSendNow }: {
  queue: AgentQueuedMessage[]
  busy: boolean
  /** The queue waits for the person: the last turn was stopped or failed. */
  held: boolean
  onEdit: (id: string, text: string) => void
  onRemove: (id: string) => void
  onSendNow: (id: string) => void
}) {
  const { t } = useTranslation('agent')
  const [editing, setEditing] = useState<{ id: string; text: string } | null>(null)
  if (!queue.length) return null
  const save = () => {
    if (editing) onEdit(editing.id, editing.text)
    setEditing(null)
  }
  return (
    <section className="agent-composer-queue" aria-label={t('composer.queued', { count: queue.length })} data-testid="agent-composer-queue-list">
      <div className="agent-composer-queue__head" role="status">
        <span>{t('composer.queued', { count: queue.length })}</span>
        <span className="agent-composer-queue__note">
          {busy ? t('composer.queueSendsNext') : held ? t('composer.queueHeld') : null}
        </span>
      </div>
      <ol className="agent-composer-queue__list">
        {queue.map((item) => {
          const text = stripAgentDocumentMentions(item.text)
          if (editing?.id === item.id) {
            return (
              <li key={item.id} className="agent-composer-queue__item is-editing" data-testid="agent-queued-message">
                <Textarea
                  className="agent-composer-queue__edit"
                  value={editing.text}
                  autoFocus
                  aria-label={t('composer.editQueued')}
                  onChange={(event) => setEditing({ id: item.id, text: event.target.value })}
                  onBlur={save}
                  onKeyDown={(event) => {
                    const nativeEvent = event.nativeEvent as KeyboardEvent
                    if (nativeEvent.isComposing || nativeEvent.keyCode === 229) return
                    if (event.key === 'Enter' && !event.shiftKey) {
                      event.preventDefault()
                      save()
                    } else if (event.key === 'Escape') {
                      event.preventDefault()
                      event.stopPropagation()
                      setEditing(null)
                    }
                  }}
                />
              </li>
            )
          }
          return (
            <li key={item.id} className="agent-composer-queue__item" data-testid="agent-queued-message">
              <span className="agent-composer-queue__text" title={text}>{text}</span>
              {!busy ? (
                <IconButton
                  icon={ArrowUp}
                  label={t('composer.sendQueued')}
                  size="2xs"
                  onClick={() => onSendNow(item.id)}
                  data-testid="agent-queued-send"
                />
              ) : null}
              <IconButton
                icon={Pencil}
                label={t('composer.editQueued')}
                size="2xs"
                onClick={() => setEditing({ id: item.id, text: item.text })}
                data-testid="agent-queued-edit"
              />
              <IconButton
                icon={Trash}
                label={t('composer.removeQueued')}
                size="2xs"
                onClick={() => onRemove(item.id)}
                data-testid="agent-queued-remove"
              />
            </li>
          )
        })}
      </ol>
    </section>
  )
}
