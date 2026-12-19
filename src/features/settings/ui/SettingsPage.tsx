import { useEffect, useState, type ReactNode } from 'react'
import { CheckIcon as Check, RotateCwIcon as RotateCw } from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import { cn } from '@/lib/cn'
import { useTranslation } from '@/i18n'

/** How long the page's "Saved" stays after a save (ms). */
const SAVED_HINT_MS = 2200

type SettingsPaneHeaderProps = {
  title: string
  description?: string
  /** When the last change on the page was saved: shows "Saved" for a moment. */
  savedAt?: number | null
}

export function SettingsPaneHeader({ title, description, savedAt }: SettingsPaneHeaderProps) {
  const { t } = useTranslation('settings')
  const [showSaved, setShowSaved] = useState(false)

  useEffect(() => {
    if (!savedAt) return
    setShowSaved(true)
    const id = window.setTimeout(() => setShowSaved(false), SAVED_HINT_MS)
    return () => window.clearTimeout(id)
  }, [savedAt])

  return (
    <header className="settings-pane-header">
      <div className="settings-pane-heading">
        <h2>{title}</h2>
        {showSaved ? (
          <span className="settings-saved" data-testid="settings-saved" role="status">
            <Check className="size-3.5" aria-hidden="true" />
            {t('common.saved')}
          </span>
        ) : null}
      </div>
      {description ? <p>{description}</p> : null}
    </header>
  )
}

type SettingsPageProps = SettingsPaneHeaderProps & {
  children?: ReactNode
  className?: string
  testId?: string
  /** A bar above the page's groups (the restart bar). */
  banner?: ReactNode
}

/** One settings page: its title (and "Saved"), an optional bar, then its groups. */
export function SettingsPage({ title, description, savedAt, children, className, testId, banner }: SettingsPageProps) {
  return (
    <div className={cn('settings-pane', className)} data-testid={testId}>
      <SettingsPaneHeader title={title} description={description} savedAt={savedAt} />
      {banner}
      {children}
    </div>
  )
}

type SettingsGroupProps = {
  title?: string
  description?: string
  children?: ReactNode
  className?: string
}

/** Rows that belong together: the title outside the card, a hairline between rows. */
export function SettingsGroup({ title, description, children, className }: SettingsGroupProps) {
  return (
    <section className={cn('settings-section', className)}>
      {title ? (
        <div className="settings-section-head">
          <h3>{title}</h3>
          {description ? <p>{description}</p> : null}
        </div>
      ) : null}
      <div className="settings-section-rows">{children}</div>
    </section>
  )
}

type SettingsRestartBarProps = {
  restarting: boolean
  onRestart: () => void
}

/** A saved change that takes effect only after a restart: "Takes effect after restart [Restart now]". */
export function SettingsRestartBar({ restarting, onRestart }: SettingsRestartBarProps) {
  const { t } = useTranslation('settings')
  return (
    <div className="settings-restart-bar" role="status" data-testid="settings-restart-bar">
      <RotateCw className="size-4 shrink-0" aria-hidden="true" />
      <span>{restarting ? t('restart.restarting') : t('restart.needed')}</span>
      <Button size="sm" variant="primary" onClick={onRestart} disabled={restarting}>
        {t('restart.now')}
      </Button>
    </div>
  )
}
