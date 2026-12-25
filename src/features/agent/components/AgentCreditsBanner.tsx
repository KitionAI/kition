import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Alert, Button } from '@kition/tessera/ui'
import type { KitionAccountStatus } from '@/features/account/public'
import { agentCreditsLow, agentCreditsWayOn, formatAgentCredits, type AgentCredits } from '../lib/agentCredits'

/** The low-balance hint was dismissed in this run of the app; it shows once. */
let lowHintDismissed = false

/**
 * Above the composer while Kition Agent answers on a Kition Cloud model: a banner when the credits are used up
 * (how to go on, with Top up or your own API key), and one quiet hint when less than a tenth of the allowance is left.
 */
export function AgentCreditsBanner({ status, credits, onTopUp, onUseOwnKey }: {
  status?: KitionAccountStatus
  credits?: AgentCredits | null
  onTopUp?: () => void
  onUseOwnKey?: () => void
}) {
  const { t, i18n } = useTranslation('agent')
  const [dismissed, setDismissed] = useState(lowHintDismissed)
  if (status === 'credits_empty') {
    const wayOn = agentCreditsWayOn(credits, Date.now())
    const date = wayOn.at === undefined ? '' : new Intl.DateTimeFormat(i18n.resolvedLanguage, { month: 'long', day: 'numeric' }).format(wayOn.at)
    return (
      <Alert
        tone="warning"
        className="agent-credits-banner"
        testId="agent-credits-banner"
        title={t('credits.usedUp')}
        description={(
          <>
            {t(`credits.wayOn.${wayOn.key}`, { date })}
            <span className="agent-credits-banner-actions">
              {onTopUp ? <Button size="xs" variant="primary" onClick={onTopUp}>{t('credits.topUp')}</Button> : null}
              {onUseOwnKey ? <Button size="xs" variant="ghost" onClick={onUseOwnKey}>{t('credits.ownKey')}</Button> : null}
            </span>
          </>
        )}
      />
    )
  }
  if (dismissed || !credits || !agentCreditsLow(credits)) return null
  const dismiss = () => {
    lowHintDismissed = true
    setDismissed(true)
  }
  return (
    <div className="agent-credits-hint" data-testid="agent-credits-hint">
      <span className="min-w-0 flex-1">{t('credits.low', { balance: formatAgentCredits(credits.balance, i18n.resolvedLanguage) })}</span>
      {onTopUp ? <Button size="2xs" variant="link" onClick={onTopUp}>{t('credits.topUp')}</Button> : null}
      <Button size="2xs" variant="ghost" onClick={dismiss}>{t('credits.dismiss')}</Button>
    </div>
  )
}
