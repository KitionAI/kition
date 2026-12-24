import { CheckIcon as Check, ChevronDownIcon as ChevronDown } from '@kition/tessera/icons/react'
import { useTranslation } from 'react-i18next'
import {
  Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList,
  Popover, PopoverContent, PopoverTrigger,
} from '@kition/tessera/ui'
import type { AgentId, AgentStatus } from '@/api/agent'
import { writeLastLocalAgent } from '@/features/agent/lib/agentDefault'
import { formatAgentCredits } from '@/features/agent/lib/agentCredits'
import type { AgentModelOption } from '@/features/agent/lib/agentConfig'
import { ProviderLogo } from '@/components/ProviderLogo'
import { cn } from '@/lib/cn'
import { AgentLogo } from './AgentLogo'

type AgentModelControlProps = {
  /** Every agent Kition knows: Kition Agent and the agents on this computer. */
  agents: AgentStatus[]
  agentId: AgentId
  /** The conversation is in use: it stays with its agent; Kition Agent can still change model. */
  locked?: boolean
  disabled?: boolean
  modelOptions: AgentModelOption[]
  selectedModelKey: string
  /** No model is set up for Kition Agent yet. */
  needsModelConfig?: boolean
  /** The Kition credits left, shown while Kition Agent answers on a Kition Cloud model. */
  kitionCredits?: number
  open: boolean
  onOpenChange: (open: boolean) => void
  /**
   * Another agent was picked. `confirmed` is what the pick does besides (remember the agent, or choose Kition Agent's
   * model), done once the switch goes ahead: the composer may ask first, and Cancel leaves both as they were.
   */
  onAgentChange?: (id: AgentId, confirmed?: () => void) => void
  onInstallAgent?: (agent: AgentStatus) => void
  onModelChange: (key: string) => void
  onConfigureModel: () => void
}

function modelLabel(option: AgentModelOption | undefined) {
  return option?.modelName ?? ''
}

/**
 * Who answers and on which model, as one control: "Kition Agent · gpt-5.5" (with the Kition
 * credits left), or an agent on this computer by its name, which brings its own model. Its menu
 * lists Kition Agent's models, searchable, then the agents on this computer; another agent starts a
 * new conversation, since an agent keeps its context in its own process.
 */
export function AgentModelControl({
  agents, agentId, locked = false, disabled = false, modelOptions, selectedModelKey, needsModelConfig = false,
  kitionCredits, open, onOpenChange, onAgentChange, onInstallAgent, onModelChange, onConfigureModel,
}: AgentModelControlProps) {
  const { t, i18n } = useTranslation('agent')
  const external = agentId !== 'kition'
  const localAgents = agents.filter((agent) => agent.kind !== 'builtin')
  const kitionAgentName = agents.find((agent) => agent.id === 'kition')?.name ?? 'Kition Agent'
  const selectedAgent = localAgents.find((agent) => agent.id === agentId)
  const selectedModel = modelOptions.find((option) => option.key === selectedModelKey) ?? modelOptions[0]
  const balance = !external && kitionCredits !== undefined ? formatAgentCredits(kitionCredits, i18n.resolvedLanguage) : ''
  const agentName = external ? selectedAgent?.name ?? agentId : kitionAgentName
  // With no model set up the trigger names no model: the Configure button beside it says so, and
  // "Set up a model" squeezed next to it left one letter in a narrow composer.
  const modelName = external || needsModelConfig ? '' : modelLabel(selectedModel)
  const title = [agentName, needsModelConfig && !external ? t('composer.setUpModel') : modelName, balance ? t('credits.balanceLabel', { balance }) : '']
    .filter(Boolean).join(' · ')
  // Kition Agent's models are offered unless the conversation stays with an agent on this computer.
  const showModels = !(locked && external)
  const showAgents = localAgents.length > 0 && !(locked && !external)

  const close = () => onOpenChange(false)
  const pickModel = (key: string) => {
    close()
    if (external && onAgentChange) onAgentChange('kition', () => onModelChange(key))
    else onModelChange(key)
  }
  const pickAgent = (agent: AgentStatus) => {
    close()
    if (!agent.installed) {
      onInstallAgent?.(agent)
      return
    }
    if (agent.id === agentId) return
    onAgentChange?.(agent.id, () => writeLastLocalAgent(agent.id))
  }

  return (
    <div className="agent-ai-model-picker agent-model-control" data-testid="agent-model-control">
      <Popover open={open} onOpenChange={onOpenChange}>
        <PopoverTrigger asChild>
          <button
            type="button"
            className={cn('agent-model-control__trigger', open && 'is-open')}
            disabled={disabled}
            aria-label={t('composer.agentAndModel')}
            aria-haspopup="listbox"
            aria-expanded={open}
            title={title}
            data-testid="agent-model-control-trigger"
          >
            {external ? <AgentLogo id={agentId} /> : null}
            <span className="agent-model-control__label">
              {/* With no model the agent's name is the whole label: never muted, so a narrow composer keeps it. */}
              <span className={cn('agent-model-control__agent', !external && !needsModelConfig && 'is-muted')}>{agentName}</span>
              {modelName ? (
                <>
                  <span className="agent-model-control__dot" aria-hidden="true">·</span>
                  <span className="agent-model-control__model">{modelName}</span>
                </>
              ) : null}
            </span>
            {balance ? (
              <span className="agent-model-control__balance" data-testid="agent-model-control-credits">
                <span aria-hidden="true">{balance}</span>
                <span className="sr-only">{t('credits.balanceLabel', { balance })}</span>
              </span>
            ) : null}
            <ChevronDown className="agent-model-control__chevron size-3.5 shrink-0" aria-hidden="true" />
          </button>
        </PopoverTrigger>
        {open ? (
          <PopoverContent
            side="top"
            align="end"
            sideOffset={8}
            collisionPadding={12}
            className="agent-composer-popover agent-model-control__menu w-[288px] p-0"
          >
            <Command label={t('composer.agentAndModel')} loop>
              {showModels && modelOptions.length > 1 ? (
                <CommandInput placeholder={t('modelPicker.searchPlaceholder')} />
              ) : null}
              <CommandList className="agent-model-control__list">
                <CommandEmpty>{t('modelPicker.noModelsFound')}</CommandEmpty>
                {showModels ? (
                  <CommandGroup heading={kitionAgentName}>
                    {needsModelConfig || !modelOptions.length ? (
                      <CommandItem value="configure-model" onSelect={() => { close(); onConfigureModel() }}>
                        {t('composer.setUpModel')}
                      </CommandItem>
                    ) : modelOptions.map((option) => {
                      const selected = !external && option.key === selectedModel?.key
                      return (
                        <CommandItem
                          key={option.key}
                          value={option.key}
                          keywords={[option.modelName, option.providerLabel]}
                          onSelect={() => pickModel(option.key)}
                          data-testid="agent-model-control-model"
                        >
                          <ProviderLogo kind={option.providerKind} />
                          <span className="agent-model-control__option">
                            <span className="agent-model-control__option-name">{option.modelName}</span>
                            {option.providerKind !== 'kition_console' ? (
                              <span className="agent-model-control__option-note">{option.providerLabel}</span>
                            ) : null}
                          </span>
                          <Check className={cn('size-4 shrink-0', !selected && 'opacity-0')} aria-hidden="true" />
                        </CommandItem>
                      )
                    })}
                  </CommandGroup>
                ) : null}
                {showAgents ? (
                  <CommandGroup heading={t('agentPicker.onThisComputer')}>
                    {localAgents
                      .filter((agent) => !locked || agent.id === agentId)
                      .map((agent) => {
                        const selected = agent.id === agentId
                        return (
                          <CommandItem
                            key={agent.id}
                            value={`agent:${agent.id}`}
                            keywords={[agent.name]}
                            disabled={locked}
                            onSelect={() => pickAgent(agent)}
                            data-testid={`agent-model-control-agent-${agent.id}`}
                          >
                            <AgentLogo id={agent.id} />
                            <span className="agent-model-control__option-name">{agent.name}</span>
                            {agent.installed && agent.kind === 'terminal' ? (
                              <span className="agent-model-control__option-note">{t('agentPicker.terminal')}</span>
                            ) : null}
                            {agent.installed ? (
                              <Check className={cn('size-4 shrink-0', !selected && 'opacity-0')} aria-hidden="true" />
                            ) : (
                              <span className="agent-model-control__option-note is-link">{t('agentPicker.notInstalled')}</span>
                            )}
                          </CommandItem>
                        )
                      })}
                  </CommandGroup>
                ) : null}
              </CommandList>
            </Command>
            {localAgents.length ? (
              <p className="agent-model-control__hint">
                {locked ? t('agentPicker.lockedHint') : t('agentPicker.newConversation')}
              </p>
            ) : null}
          </PopoverContent>
        ) : null}
      </Popover>
    </div>
  )
}
