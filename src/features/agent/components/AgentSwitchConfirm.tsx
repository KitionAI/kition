import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'
import type { AgentId, AgentStatus } from '@/api/agent'

/**
 * Switching agents from the composer. Another agent starts a new chat, so when the chat has something in it
 * (`hasContent`) the switch waits for Start or Cancel on a line under the agent control, and so does what the pick
 * does besides (`confirmed`: remember the agent, choose Kition Agent's model). The line goes when the chat's agent,
 * its lock or its work changes.
 */
export function useAgentSwitchConfirm({ agentId, agents, locked, busy, hasContent, onAgentChange, onCancel }: {
  agentId: AgentId
  agents: AgentStatus[]
  locked: boolean
  busy: boolean
  hasContent: boolean
  onAgentChange?: (id: AgentId) => void
  /** Cancel or Esc: the chat is kept. */
  onCancel: () => void
}): { request?: (id: AgentId, confirmed?: () => void) => void; line: ReactNode } {
  const [pending, setPending] = useState<{ agent: AgentId; confirmed?: () => void } | null>(null)
  useEffect(() => { setPending(null) }, [agentId, locked, busy])
  if (!onAgentChange) return { line: null }
  const request = (id: AgentId, confirmed?: () => void) => {
    if (id === agentId) return
    if (hasContent) {
      setPending({ agent: id, confirmed })
      return
    }
    onAgentChange(id)
    confirmed?.()
  }
  const picked = agents.find((agent) => agent.id === pending?.agent)
  const line = pending ? (
    <AgentSwitchConfirm
      agent={picked?.name ?? pending.agent}
      keeps={picked?.kind === 'terminal'}
      onStart={() => {
        setPending(null)
        onAgentChange(pending.agent)
        pending.confirmed?.()
      }}
      onCancel={() => {
        setPending(null)
        onCancel()
      }}
    />
  ) : null
  return { request, line }
}

/**
 * The line under the agent control when the chat has something in it: switching to `agent` starts a new chat, so
 * the person says Start or Cancel first. Start takes the focus; Esc cancels.
 */
function AgentSwitchConfirm({ agent, keeps, onStart, onCancel }: {
  /** The name of the agent switched to. */
  agent: string
  /** The agent runs in a terminal, which takes no composer: this chat stays in the history with what it holds. */
  keeps: boolean
  onStart: () => void
  onCancel: () => void
}) {
  const { t } = useTranslation('agent')
  const textId = useId()
  const startRef = useRef<HTMLButtonElement | null>(null)
  // After the menu that asked has closed and handed the focus back to its trigger.
  useEffect(() => {
    const timer = window.setTimeout(() => startRef.current?.focus(), 0)
    return () => window.clearTimeout(timer)
  }, [])
  return (
    <div
      className="agent-switch-confirm"
      role="group"
      aria-labelledby={textId}
      data-testid="agent-switch-confirm"
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || event.nativeEvent.isComposing) return
        event.preventDefault()
        event.stopPropagation()
        onCancel()
      }}
    >
      <span id={textId} className="agent-switch-confirm__text">{t(keeps ? 'agentPicker.switchConfirmKeep' : 'agentPicker.switchConfirm', { agent })}</span>
      <Button ref={startRef} size="2xs" variant="primary" onClick={onStart} data-testid="agent-switch-start">
        {t('agentPicker.switchStart')}
      </Button>
      <Button size="2xs" variant="ghost" onClick={onCancel} data-testid="agent-switch-cancel">
        {t('agentPicker.switchCancel')}
      </Button>
    </div>
  )
}
