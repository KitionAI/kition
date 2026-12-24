import type { ReactNode } from 'react'
import { RotateCcwIcon as RotateCcw } from '@kition/tessera/icons/react'
import { IconButton } from '@kition/tessera/ui'
import { cn } from '@/lib/cn'
import { useTranslation } from '@/i18n'

export type SettingsRowProps = {
  title: string
  /** A small picture before the title (an agent's logo). */
  icon?: ReactNode
  description?: ReactNode
  /** The setting this row shows, unique in Settings (`settingsRegistry.spec.ts` checks it): its search and link target. */
  settingKey?: string
  /** A quiet line under the description ("Default: 14"). */
  note?: ReactNode
  /** Why the control cannot be used now; disables it. */
  disabledReason?: string
  /** The last save of this row failed: the value is rolled back and this says why. */
  error?: string
  /** Puts the setting back to its default; shown only while it differs from the default. */
  onReset?: () => void
  /** The id of the control, so the title names it. */
  controlId?: string
  children?: ReactNode
  className?: string
  /** What kind of row it is (`switch`, `secret`, …), for styles and tests. */
  kind?: string
}

/** One setting: title and description on the left, the control on the right, then its feedback. */
export function SettingsRow({
  title, icon, description, settingKey, note, disabledReason, error, onReset, controlId, children, className, kind,
}: SettingsRowProps) {
  const { t } = useTranslation('settings')
  return (
    <div
      className={cn('settings-row', Boolean(disabledReason) && 'is-disabled', Boolean(error) && 'has-error', className)}
      data-setting-key={settingKey}
      data-row-kind={kind}
    >
      <div className="settings-row-copy">
        {controlId ? <label htmlFor={controlId}><strong>{title}</strong></label> : <strong className={cn(Boolean(icon) && 'inline-flex items-center gap-2')}>{icon}{title}</strong>}
        {description ? <p>{description}</p> : null}
        {disabledReason ? <p className="settings-row-reason">{disabledReason}</p> : null}
        {note ? <p className="settings-row-note">{note}</p> : null}
      </div>
      {children || onReset ? (
        <div className="settings-row-control">
          {onReset ? (
            <IconButton
              icon={RotateCcw}
              label={t('row.resetToDefault', { setting: title })}
              size="sm"
              onClick={onReset}
              className="settings-row-reset"
            />
          ) : null}
          {children}
        </div>
      ) : null}
      {error ? <p className="settings-row-error" role="alert">{error}</p> : null}
    </div>
  )
}
