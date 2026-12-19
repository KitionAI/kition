import { CheckIcon as Check, ChevronDownIcon as ChevronDown } from '@kition/tessera/icons/react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Popover, PopoverAnchor, PopoverContent, PopoverTrigger } from '@kition/tessera/ui'
import type { AgentId, AgentStatus } from '@/api/agent'
import { readLastLocalAgent, writeLastLocalAgent } from '@/features/agent/lib/agentDefault'
import { formatAgentCredits } from '@/features/agent/lib/agentCredits'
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

/** `large` is the 32 px badge that heads AI Chat's empty state. */
export function AgentMonogram({ id, selected = false, size = 'small' }: { id: AgentId; selected?: boolean; size?: 'small' | 'large' }) {
  return (
    <span
      aria-hidden="true"
      className={cn('agent-monogram', selected && 'is-selected', size === 'large' && 'is-large')}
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
  /** The conversation is in use: it stays with its agent, shown by name only. */
  locked?: boolean
  /** Opens an agent's install page. */
  onInstall?: (agent: AgentStatus) => void
  onChange: (id: AgentId) => void
  /** The Kition credits left, shown with Kition Agent when it answers on a Kition Cloud model. */
  kitionCredits?: number
}

/**
 * Who answers the session, in two steps: API (Kition Agent on the
 * configured models; the model picker follows this control) or Agent (one
 * of the agents installed on this computer, picked in the menu next to it).
 * Switching starts a new conversation, because an external agent keeps its
 * context in its own process.
 */
export function AgentPicker({ agents, value, disabled = false, locked = false, onInstall, onChange, kitionCredits }: AgentPickerProps) {
  const { t, i18n } = useTranslation('agent')
  const [open, setOpen] = useState(false)
  const balance = kitionCredits === undefined ? '' : formatAgentCredits(kitionCredits, i18n.resolvedLanguage)
  const local = agents.filter((agent) => agent.kind !== 'builtin')
  const isAgent = value !== 'kition'
  const selected = local.find((agent) => agent.id === value)

  if (locked) {
    // Kition Agent's model picker already says who answers.
    if (!isAgent) return null
    return (
      <span
        className="agent-ai-agent-picker agent-mode is-locked"
        title={t('agentPicker.lockedHint')}
        data-testid="agent-picker-locked"
      >
        <AgentMonogram id={value} />
        <span className="truncate">{selected?.name ?? value}</span>
      </span>
    )
  }

  const change = (id: AgentId) => {
    writeLastLocalAgent(id)
    onChange(id)
  }

  const toApi = () => {
    if (isAgent) onChange('kition')
  }

  const toAgent = () => {
    if (isAgent) return
    const installed = local.filter((agent) => agent.installed)
    const last = readLastLocalAgent()
    const next = installed.find((agent) => agent.id === last) ?? installed[0]
    if (next) change(next.id)
    else setOpen(true)
  }

  const pick = (agent: AgentStatus) => {
    setOpen(false)
    if (!agent.installed) {
      onInstall?.(agent)
      return
    }
    if (agent.id !== value) change(agent.id)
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
      <PopoverAnchor asChild>
        <div className="agent-mode" data-testid="agent-picker">
          <div className="agent-mode__switch" role="radiogroup" aria-label={t('agentPicker.choose')}>
            <button
              type="button"
              role="radio"
              aria-checked={!isAgent}
              className={cn('agent-mode__option', !isAgent && 'is-selected')}
              disabled={disabled}
              onClick={toApi}
              data-testid="agent-mode-api"
              title={balance ? `${t('agentPicker.apiHint')} · ${t('credits.balanceLabel', { balance })}` : t('agentPicker.apiHint')}
            >
              {t('agentPicker.api')}
              {balance ? (
                <span className="agent-mode__balance" data-testid="agent-mode-credits">
                  <span aria-hidden="true">{balance}</span>
                  <span className="sr-only">{t('credits.balanceLabel', { balance })}</span>
                </span>
              ) : null}
            </button>
            <button
              type="button"
              role="radio"
              aria-checked={isAgent}
              className={cn('agent-mode__option', isAgent && 'is-selected')}
              disabled={disabled}
              onClick={toAgent}
              data-testid="agent-mode-agent"
              title={t('agentPicker.agentHint')}
            >
              {t('agentPicker.agent')}
            </button>
          </div>
          {isAgent ? (
            <PopoverTrigger asChild>
              <button
                type="button"
                className={cn('agent-ai-agent-picker', open && 'is-open')}
                disabled={disabled}
                aria-label={t('agentPicker.chooseAgent')}
                aria-haspopup="listbox"
                aria-expanded={open}
                data-testid="agent-picker-menu"
                title={selected?.name}
              >
                <AgentMonogram id={value} />
                <span className="truncate">{selected?.name ?? value}</span>
                <ChevronDown className={cn('size-3.5 shrink-0 transition-transform duration-200', open && 'rotate-180')} />
              </button>
            </PopoverTrigger>
          ) : null}
        </div>
      </PopoverAnchor>
      {open ? (
        <PopoverContent
          side="top"
          align="end"
          sideOffset={8}
          collisionPadding={12}
          className="agent-composer-popover agent-picker w-[260px] rounded-xl p-2"
        >
          <div className="agent-picker__group">{t('agentPicker.onThisComputer')}</div>
          <div role="listbox" aria-label={t('agentPicker.chooseAgent')}>
            {local.map(row)}
          </div>
          <p className="agent-picker__hint">{t('agentPicker.newConversation')}</p>
        </PopoverContent>
      ) : null}
    </Popover>
  )
}
