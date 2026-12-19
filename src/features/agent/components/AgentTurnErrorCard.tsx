import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'
import { CircleAlertIcon as CircleAlert, Clock3Icon as Clock3 } from '@kition/tessera/icons/react'
import { cn } from '@/lib/cn'
import { openSettings, type SettingsTarget } from '@/features/settings/public'
import type { AgentTimelineLocale } from '../lib/agentTimeline'
import { agentFailedAfter, type AgentSettingsSection, type AgentTurnError } from '../lib/agentTurnError'

/** The row of each settings page the card opens: the proxy for a network failure, the API key for a model. */
const SETTINGS_ROW: Record<AgentSettingsSection, SettingsTarget['row']> = {
  network: 'proxy.enabled',
  models: 'providers.apiKey',
  account: undefined,
}

/** Opens Settings at `section`, at the row that helps. */
function openAgentSettings(section: AgentSettingsSection) {
  const row = SETTINGS_ROW[section]
  openSettings(row ? { page: section, row } : { page: section })
}

const SHOWN_STEPS = 3

/**
 * A failed or interrupted turn, inside the turn: the cause as one sentence, what already took effect and what did
 * not, and what to do next (Retry or Continue, Copy error, the settings that help, Top up for credits). The card of
 * the latest turn is announced once, as an alert; older ones are not.
 */
export function AgentTurnErrorCard({ error, locale, announce = false, onRetry, onContinue, onTopUp }: {
  error: AgentTurnError
  locale: AgentTimelineLocale
  announce?: boolean
  onRetry?: () => void
  onContinue?: () => void
  onTopUp?: () => void
}) {
  const { t } = useTranslation('agent')
  const [copied, setCopied] = useState(false)
  const timer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  const interrupted = error.state === 'interrupted'

  const copy = () => {
    void navigator.clipboard?.writeText(error.raw).then(() => {
      setCopied(true)
      window.clearTimeout(timer.current)
      timer.current = window.setTimeout(() => setCopied(false), 2000)
    }, () => undefined)
  }

  const shownSteps = error.notDone.slice(0, SHOWN_STEPS)
  const moreSteps = error.notDone.length - shownSteps.length
  const settings = error.settings
  return (
    <div
      className={cn('agent-turn-error', `is-${error.state}`)}
      role={announce ? 'alert' : undefined}
      data-testid="agent-turn-error"
      data-cause={error.cause}
    >
      <div className="agent-turn-error-head">
        <span className="agent-turn-icon">
          {interrupted ? <Clock3 className="size-3.5" aria-hidden="true" /> : <CircleAlert className="size-3.5" aria-hidden="true" />}
        </span>
        <div className="min-w-0">
          {interrupted ? <p className="agent-turn-error-title">{t('timeline.activity.completionUnknown')}</p> : null}
          <p className={interrupted ? 'agent-turn-error-text' : 'agent-turn-error-title'}>{error.sentence}</p>
          {error.detail ? <p className="agent-turn-error-detail">{error.detail}</p> : null}
        </div>
      </div>
      <ul className="agent-turn-error-effects">
        <li>
          {error.kept.length
            ? t('turnError.kept', { count: error.kept.length, files: new Intl.ListFormat(locale, { type: 'conjunction' }).format(error.kept) })
            : t('turnError.nothingChanged')}
        </li>
        {interrupted ? null : (
          <li>
            {shownSteps.length
              ? t('turnError.notDone', { steps: [...shownSteps, ...(moreSteps > 0 ? [t('turnError.moreSteps', { count: moreSteps })] : [])].join(', ') })
              : t('turnError.restNotDone')}
          </li>
        )}
      </ul>
      <div className="agent-turn-error-actions">
        {interrupted && onContinue ? (
          <Button size="xs" variant="secondary" onClick={onContinue} data-testid="agent-turn-continue">{t('turnError.continue')}</Button>
        ) : null}
        {!interrupted && onRetry ? (
          <Button size="xs" variant="secondary" onClick={onRetry} data-testid="agent-turn-retry">{t('turnError.retry')}</Button>
        ) : null}
        {error.cause === 'credits' && onTopUp ? (
          <Button size="xs" variant="ghost" onClick={onTopUp}>{t('credits.topUp')}</Button>
        ) : null}
        {!interrupted ? (
          <Button size="xs" variant="ghost" onClick={copy} data-testid="agent-turn-copy-error">
            {copied ? t('turnError.copied') : t('turnError.copy')}
          </Button>
        ) : null}
        {settings ? (
          <Button size="xs" variant="ghost" onClick={() => openAgentSettings(settings)} data-testid="agent-turn-open-settings">
            {t('turnError.openSettings')}
          </Button>
        ) : null}
      </div>
      {/* Under a second there is no time worth showing. */}
      {interrupted || error.tookMs < 1000 ? null : <p className="agent-turn-error-footer">{agentFailedAfter(error, locale)}</p>}
    </div>
  )
}
