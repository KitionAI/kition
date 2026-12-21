import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'
import { openExternalURL } from '@/services/desktop'
import { downloadUpdate, installUpdate } from '@/services/desktopUpdates'
import { dismissVersion, isVersionDismissed } from './dismissedVersion'
import { formatUpdateBytes } from './formatUpdateBytes'
import { releaseNotesURL } from './releaseNotes'
import { useUpdateState } from './useUpdateState'

export function UpdateBanner() {
  const { t, i18n } = useTranslation('settings')
  const state = useUpdateState()
  const [tick, setTick] = useState(0)

  const phase = state.phase
  const dismissed =
    phase === 'available' && isVersionDismissed((state as any).version)
  const visible = (
    phase === 'available' ||
    phase === 'downloading' ||
    phase === 'downloaded'
  ) && !dismissed

  if (!visible) {
    return null
  }

  void tick

  if (phase === 'available') {
    const version = (state as any).version as string | undefined
    return (
      <div className="kition-update-banner kition-update-banner--info" role="status">
        <span className="kition-update-banner__label">
          {version ? t('updates.availableVersion', { version }) : t('updates.availableGeneric')}
        </span>
        <div className="kition-update-banner__actions">
          <Button
            variant="primary"
            size="sm"
            className="kition-update-banner__primary"
            onClick={() => void downloadUpdate()}
          >
            {t('updates.download')}
          </Button>
          {version ? (
            <Button variant="ghost" size="sm" onClick={() => void openExternalURL(releaseNotesURL(version))}>
              {t('updates.viewReleaseNotes')}
            </Button>
          ) : null}
          <Button variant="ghost" size="sm" onClick={() => { if (version) dismissVersion(version); setTick((n) => n + 1) }}>
            {t('updates.later')}
          </Button>
        </div>
      </div>
    )
  }

  if (phase === 'downloading') {
    const s = state as Extract<typeof state, { phase: 'downloading' }>
    return (
      <div className="kition-update-banner kition-update-banner--info" role="status">
        <div className="kition-update-banner__download-row">
          <span className="kition-update-banner__label">
            {t('updates.downloadingProgress', { percent: Math.round(s.percent) })}
          </span>
          <span className="kition-update-banner__meta">
            {formatUpdateBytes(s.transferred, i18n.resolvedLanguage)} / {formatUpdateBytes(s.total, i18n.resolvedLanguage)}
          </span>
        </div>
        <span className="kition-update-banner__progress">
          <span style={{ width: `${Math.round(s.percent)}%` }} />
        </span>
      </div>
    )
  }

  if (phase === 'downloaded') {
    const s = state as Extract<typeof state, { phase: 'downloaded' }>
    return (
      <div className="kition-update-banner kition-update-banner--success" role="status">
        <span className="kition-update-banner__label">{t('updates.readyToInstall', { version: s.version })}</span>
        <Button
          variant="primary"
          size="sm"
          className="kition-update-banner__primary"
          onClick={() => void installUpdate()}
        >
          {t('updates.restartAndInstall')}
        </Button>
      </div>
    )
  }

  return null
}
