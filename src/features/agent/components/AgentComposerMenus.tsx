import { EllipsisIcon as Ellipsis, XIcon as X } from '@kition/tessera/icons/react'
import { useEffect, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Command, CommandGroup, CommandItem, CommandList, CommandShortcut, Popover, PopoverContent, PopoverTrigger,
} from '@kition/tessera/ui'
import type { AgentKitEditMode } from '@/api/agent'
import type { AgentSlashCommandId } from '../lib/agentSlashCommands'
import { AgentKitEditModeToggle } from './AgentKitEditModeToggle'

/**
 * In a panel below about 380px (the composer is 32px narrower), the footer keeps +, the agent and
 * model, … and Send; the write mode and an account action move into "…".
 */
const NARROW_COMPOSER_WIDTH = 348

/** Watches the composer's width: true below `NARROW_COMPOSER_WIDTH`. */
export function useNarrowComposer(element: HTMLElement | null) {
  const [narrow, setNarrow] = useState(false)
  useEffect(() => {
    if (!element || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width ?? element.getBoundingClientRect().width
      if (width > 0) setNarrow(width < NARROW_COMPOSER_WIDTH)
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [element])
  return narrow
}

/** "…": the write mode (for an agent that has one) and, in a narrow composer, the account action (`children`). */
export function AgentComposerOverflow({ writeMode, open, onOpenChange, children }: {
  writeMode: boolean
  open: boolean
  onOpenChange: (open: boolean) => void
  children?: ReactNode
}) {
  const { t } = useTranslation('agent')
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger asChild>
        <button
          type="button"
          className="agent-composer-tool agent-ai-overflow size-8 !p-0"
          aria-label={t('composer.more')}
          title={t('composer.more')}
          aria-expanded={open}
          data-testid="agent-composer-overflow"
        >
          <Ellipsis className="size-4" aria-hidden="true" />
        </button>
      </PopoverTrigger>
      {open ? (
        <PopoverContent
          side="top"
          align="end"
          sideOffset={8}
          collisionPadding={12}
          className="agent-composer-popover agent-ai-overflow-menu"
          data-testid="agent-composer-overflow-menu"
        >
          {writeMode ? (
            <div className="agent-ai-overflow-menu__row">
              <span className="agent-ai-overflow-menu__label">{t('kitEditMode.label')}</span>
              <AgentKitEditModeToggle fill />
            </div>
          ) : null}
          {children}
        </PopoverContent>
      ) : null}
    </Popover>
  )
}

/**
 * The composer's slash commands while `/` starts the message. The keyboard stays in the message box:
 * the composer moves `active` with ↑ and ↓ and runs it on Enter or Tab; a click runs a command too.
 */
export function AgentSlashMenu({ commands, active, editMode, canCompare, onActiveChange, onRun }: {
  commands: AgentSlashCommandId[]
  active: AgentSlashCommandId
  editMode: AgentKitEditMode
  /** The agent made changes `/compare` can compare. */
  canCompare: boolean
  onActiveChange: (id: string) => void
  onRun: (id: AgentSlashCommandId) => void
}) {
  const { t } = useTranslation('agent')
  return (
    <Command
      className="agent-slash-menu"
      label={t('composer.slash.label')}
      shouldFilter={false}
      value={active}
      onValueChange={onActiveChange}
      data-testid="agent-slash-menu"
    >
      <CommandList>
        <CommandGroup heading={t('composer.slash.heading')}>
          {commands.map((id) => (
            <CommandItem
              key={id}
              value={id}
              disabled={id === 'compare' && !canCompare}
              onMouseDown={(event) => event.preventDefault()}
              onSelect={() => onRun(id)}
              data-testid={`agent-slash-${id}`}
            >
              <span className="agent-slash-menu__text">
                <span className="agent-slash-menu__name">
                  {id === 'draft'
                    ? t(editMode === 'draft' ? 'composer.slash.commands.live' : 'composer.slash.commands.draft')
                    : t(`composer.slash.commands.${id}`)}
                </span>
                <span className="agent-slash-menu__hint">
                  {id === 'compare' && !canCompare ? t('composer.slash.compareNone') : t(`composer.slash.hints.${id}`)}
                </span>
              </span>
              <CommandShortcut>/{id}</CommandShortcut>
            </CommandItem>
          ))}
        </CommandGroup>
      </CommandList>
    </Command>
  )
}

const HELP_KEYS = ['enter', 'shiftEnter', 'modEnter', 'escape', 'arrowUp', 'mention', 'slash'] as const

/** `/help`: the composer's keys and commands, until closed (Esc in the message box closes it too). */
export function AgentComposerHelp({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation('agent')
  return (
    <div className="agent-composer-help" role="note" aria-label={t('composer.help.title')} data-testid="agent-composer-help">
      <div className="agent-composer-help__head">
        <strong>{t('composer.help.title')}</strong>
        <button
          type="button"
          className="agent-composer-help__close"
          aria-label={t('composer.help.close')}
          title={t('composer.help.close')}
          onClick={onClose}
        >
          <X className="size-3.5" aria-hidden="true" />
        </button>
      </div>
      <dl className="agent-composer-help__keys">
        {HELP_KEYS.map((key) => (
          <div key={key}>
            <dt><kbd>{t(`composer.help.keys.${key}`)}</kbd></dt>
            <dd>{t(`composer.help.does.${key}`)}</dd>
          </div>
        ))}
      </dl>
    </div>
  )
}
