import { CheckIcon as Check, ChevronDownIcon as ChevronDown } from '@kition/tessera/icons/react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Popover, PopoverContent, PopoverTrigger } from '@kition/tessera/ui'
import type { AgentId, AgentStatus } from '@/api/agent'
import { cn } from '@/lib/cn'

/** The neutral monogram of an agent: no vendor logos in Kition's chrome. */
const MONOGRAMS: Record<AgentId, string> = {
  kition: 'K',
  codex: 'Cx',
  'codex-terminal': 'Cx',
  claude: 'C',
  gemini: 'G',
  grok: 'Gk',
}

export function AgentMonogram({ id, selected = false }: { id: AgentId; selected?: boolean }) {
  return (
    <span
      aria-hidden="true"
      className={cn('agent-monogram', selected && 'is-selected')}
      data-agent={id}
    >
      {MONOGRAMS[id] ?? id.slice(0, 2)}
    </span>
  )
}

type AgentPickerProps = {
  agents: AgentStatus[]
  value: AgentId
  disabled?: boolean
  /** Opens an agent's install page. */
  onInstall?: (agent: AgentStatus) => void
  onChange: (id: AgentId) => void
}

/**
 * Who answers the session: Kition Agent on the configured models, or an
 * agent installed on this computer. Picking another agent starts a new
 * conversation, because an external agent keeps its context in its own
 * process.
 */
export function AgentPicker({ agents, value, disabled = false, onInstall, onChange }: AgentPickerProps) {
  const { t } = useTranslation('agent')
  const [open, setOpen] = useState(false)
  const selected = agents.find((agent) => agent.id === value)
  const builtin = agents.filter((agent) => agent.kind === 'builtin')
  const local = agents.filter((agent) => agent.kind !== 'builtin')

  const pick = (agent: AgentStatus) => {
    setOpen(false)
    if (!agent.installed) {
      onInstall?.(agent)
      return
    }
    if (agent.id !== value) onChange(agent.id)
  }

  const row = (agent: AgentStatus) => {
    const isSelected = agent.id === value
    return (
      <button
        key={agent.id}
        type="button"
        role="option"
        aria-selected={isSelected}
        aria-disabled={!agent.installed}
        data-testid={`agent-picker-option-${agent.id}`}
        className={cn('agent-picker__option', isSelected && 'is-selected', !agent.installed && 'is-missing')}
        onClick={() => pick(agent)}
      >
        <AgentMonogram id={agent.id} selected={isSelected} />
        <span className="agent-picker__name">{agent.name}</span>
        {agent.installed && agent.kind === 'terminal' ? (
          <span className="agent-picker__note is-plain">{t('agentPicker.terminal')}</span>
        ) : null}
        {agent.installed ? (
          <Check className={cn('size-4 shrink-0', !isSelected && 'opacity-0')} />
        ) : (
          <span className="agent-picker__note">{t('agentPicker.notInstalled')}</span>
        )}
      </button>
    )
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          className={cn('agent-ai-agent-picker', open && 'is-open')}
          disabled={disabled}
          aria-label={t('agentPicker.choose')}
          aria-haspopup="listbox"
          aria-expanded={open}
          data-testid="agent-picker"
          title={selected?.name}
        >
          <AgentMonogram id={value} />
          <span className="truncate">{selected?.name ?? value}</span>
          <ChevronDown className={cn('size-3.5 shrink-0 transition-transform duration-200', open && 'rotate-180')} />
        </button>
      </PopoverTrigger>
      {open ? (
        <PopoverContent
          side="top"
          align="end"
          sideOffset={8}
          collisionPadding={12}
          className="agent-composer-popover agent-picker w-[260px] rounded-xl p-2"
        >
          <div role="listbox" aria-label={t('agentPicker.choose')}>
            {builtin.map(row)}
            {local.length ? (
              <>
                <div className="agent-picker__group">{t('agentPicker.onThisComputer')}</div>
                {local.map(row)}
              </>
            ) : null}
          </div>
          <p className="agent-picker__hint">{t('agentPicker.newConversation')}</p>
        </PopoverContent>
      ) : null}
    </Popover>
  )
}
