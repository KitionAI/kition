import { useEffect, useId, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'

/**
 * The line under the agent control when the chat has something in it: switching to `agent` starts a new chat, so
 * the person says Start or Cancel first. Start takes the focus; Esc cancels.
 */
export function AgentSwitchConfirm({ agent, onStart, onCancel }: {
  /** The name of the agent switched to. */
  agent: string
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
      <span id={textId} className="agent-switch-confirm__text">{t('agentPicker.switchConfirm', { agent })}</span>
      <Button ref={startRef} size="2xs" variant="primary" onClick={onStart} data-testid="agent-switch-start">
        {t('agentPicker.switchStart')}
      </Button>
      <Button size="2xs" variant="ghost" onClick={onCancel} data-testid="agent-switch-cancel">
        {t('agentPicker.switchCancel')}
      </Button>
    </div>
  )
}
