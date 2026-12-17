import { ShieldAlertIcon as ShieldAlert } from '@kition/tessera/icons/react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { AgentApproval } from '../lib/agentSessionView'
import './AgentShellApprovalCard.css'

/**
 * An external agent's permission request: what it wants to do and the
 * answers it offers. The first "allow" answer is the primary button.
 */
export function AgentPermissionCard({
  approval,
  agentName,
  onAnswer,
}: {
  approval: AgentApproval
  agentName: string
  onAnswer?: (callId: string, optionId: string) => Promise<void> | void
}) {
  const { t } = useTranslation('agent')
  const [answering, setAnswering] = useState(false)
  const options = approval.options ?? []
  const primary = options.find((option) => option.kind === 'allow_once') ?? options.find((option) => option.kind.startsWith('allow'))

  const answer = async (optionId: string) => {
    if (!onAnswer) return
    setAnswering(true)
    try {
      await onAnswer(approval.callId, optionId)
    } finally {
      setAnswering(false)
    }
  }

  return (
    <section className="agent-shell-approval" data-testid="agent-permission">
      <div className="agent-shell-approval__header">
        <span className="agent-shell-approval__icon" aria-hidden="true">
          <ShieldAlert className="size-4" />
        </span>
        <span>{t('permission.eyebrow', { agent: agentName })}</span>
      </div>
      {approval.reason ? (
        <div className="agent-shell-approval__command">
          <code>{approval.reason}</code>
        </div>
      ) : null}
      <div className="agent-shell-approval__actions">
        {options.map((option) => (
          <button
            key={option.id}
            type="button"
            className={option === primary
              ? 'agent-shell-approval__allow'
              : option.kind.startsWith('allow')
                ? 'agent-shell-approval__remember'
                : 'agent-shell-approval__deny'}
            disabled={answering || !onAnswer}
            onClick={() => void answer(option.id)}
          >
            {option.name}
          </button>
        ))}
      </div>
    </section>
  )
}
