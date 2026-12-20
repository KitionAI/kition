import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { DownloadIcon as Download, FileTextIcon as FileText, RotateCwIcon as RotateCw, XIcon as X } from '@kition/tessera/icons/react'
import { openExternalURL } from '@/services/desktop'
import { checkForUpdates, downloadUpdate, installUpdate, type UpdateState } from '@/services/desktopUpdates'
import { dismissVersion, isVersionDismissed } from './dismissedVersion'
import { formatUpdateBytes } from './formatUpdateBytes'
import { releaseNotesURL } from './releaseNotes'
import { useUpdateState } from './useUpdateState'

/** Why the download failed, in the person's words, for the failed pill's tooltip. */
function failureReason(t: (key: string) => string, state: Extract<UpdateState, { phase: 'error' }>) {
  if (state.errorKind === 'network') return t('updates.errorNetwork')
  if (state.errorKind === 'verification') return t('updates.errorVerification')
  if (state.errorKind === 'disk') return t('updates.errorDisk')
  if (state.errorKind === 'rate-limit') return t('updates.errorRateLimit')
  return t('updatesPage.update.downloadFailed')
}

/** Checks again (the updater lets go of an update whose download failed), then downloads it. */
async function retryDownload() {
  const next = await checkForUpdates()
  if (next.phase === 'available') await downloadUpdate()
}

/**
 * The update pill above the sidebar's footer row: a new version (Download, its release notes, or
 * Later, which hides that version until a newer one comes), "Downloading 42%", "Restart to update",
 * or "Update failed · Retry" when the download or the install failed. A failed background check
 * stays out of the workspace (Settings › Updates shows it).
 */
export function UpdateBanner() {
  const { t } = useTranslation('settings')
  const state = useUpdateState()
  const [dismissed, setDismissed] = useState<string | null>(null)
  const [installFailed, setInstallFailed] = useState(false)
  const [busy, setBusy] = useState(false)

  async function run(action: () => Promise<void>, onFail?: () => void) {
    setBusy(true)
    try {
      await action()
    } catch {
      onFail?.()
    } finally {
      setBusy(false)
    }
  }

  if (state.phase === 'available') {
    const version = state.version
    if (isVersionDismissed(version) || (version && dismissed === version)) return null
    return (
      <div className="kition-update-pill kition-update-banner--info" role="status" data-testid="update-pill" data-phase="available">
        <button
          type="button"
          className="kition-update-pill__main"
          title={version ? t('updates.availableVersion', { version }) : t('updates.availableGeneric')}
          disabled={busy}
          onClick={() => void run(downloadUpdate)}
        >
          <Download aria-hidden="true" />
          <span className="kition-update-banner__label">
            {version ? t('updatesPage.update.actionDownload', { version }) : t('updates.download')}
          </span>
        </button>
        {version ? (
          <button
            type="button"
            className="kition-update-pill__icon"
            title={t('updates.viewReleaseNotes')}
            onClick={() => void openExternalURL(releaseNotesURL(version))}
          >
            <FileText aria-hidden="true" />
            <span className="sr-only">{t('updates.viewReleaseNotes')}</span>
          </button>
        ) : null}
        <button
          type="button"
          className="kition-update-pill__icon"
          title={t('updates.later')}
          onClick={() => {
            if (!version) return
            dismissVersion(version)
            setDismissed(version)
          }}
        >
          <X aria-hidden="true" />
          <span className="sr-only">{t('updates.later')}</span>
        </button>
      </div>
    )
  }

  if (state.phase === 'downloading') {
    const percent = Math.round(Math.min(100, Math.max(0, state.percent || 0)))
    return (
      <div className="kition-update-pill kition-update-banner--info" role="status" data-testid="update-pill" data-phase="downloading">
        <span className="kition-update-pill__text kition-update-banner__label">{t('updates.pillDownloading', { percent })}</span>
        <span className="kition-update-banner__meta">
          {formatUpdateBytes(state.transferred)} / {formatUpdateBytes(state.total)}
        </span>
        <span className="kition-update-banner__progress" aria-hidden="true">
          <span style={{ width: `${percent}%` }} />
        </span>
      </div>
    )
  }

  if (state.phase === 'downloaded' && !installFailed) {
    return (
      <div className="kition-update-pill kition-update-banner--success" role="status" data-testid="update-pill" data-phase="downloaded">
        <button
          type="button"
          className="kition-update-pill__main"
          title={state.version ? t('updates.readyToInstall', { version: state.version }) : undefined}
          disabled={busy}
          onClick={() => void run(installUpdate, () => setInstallFailed(true))}
        >
          <RotateCw aria-hidden="true" />
          <span className="kition-update-banner__label">{t('updates.pillRestart')}</span>
        </button>
      </div>
    )
  }

  const downloadFailed = state.phase === 'error' && state.phaseAtError === 'downloading'
  if (downloadFailed || (state.phase === 'downloaded' && installFailed)) {
    return (
      <div className="kition-update-pill kition-update-banner--failed" role="status" data-testid="update-pill" data-phase="failed">
        <span
          className="kition-update-pill__text kition-update-banner__label"
          title={downloadFailed ? failureReason(t, state) : t('updatesPage.update.installFailed')}
        >
          {t('updates.pillFailed')}
        </span>
        <span className="kition-update-pill__separator" aria-hidden="true" />
        <button
          type="button"
          className="kition-update-pill__action"
          disabled={busy}
          onClick={() => {
            if (downloadFailed) {
              void run(retryDownload)
              return
            }
            setInstallFailed(false)
            void run(installUpdate, () => setInstallFailed(true))
          }}
        >
          {t('updates.pillRetry')}
        </button>
      </div>
    )
  }

  return null
}
