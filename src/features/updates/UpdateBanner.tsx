import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'
import { DownloadIcon as Download, FileTextIcon as FileText, RotateCwIcon as RotateCw, XIcon as X } from '@kition/tessera/icons/react'
import { openExternalURL } from '@/services/desktop'
import { checkForUpdates, downloadUpdate, type UpdateState } from '@/services/desktopUpdates'
import { dismissVersion, isVersionDismissed } from './dismissedVersion'
import { formatUpdateBytes } from './formatUpdateBytes'
import { installDownloadedUpdate, useUpdateInstallFailed } from './installFailure'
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

/**
 * The update pill above the sidebar's footer row: a new version (Download, its release notes, or
 * Later, which hides that version until a newer one comes), "Downloading 42%", "Restart to update",
 * or "Update failed · Retry" when the download or the install failed. A failed background check
 * stays out of the workspace (Settings › Updates shows it); a check the person started with Retry
 * that fails (still offline) keeps the failed pill, so Retry stays at hand.
 */
export function UpdateBanner() {
  const { t } = useTranslation('settings')
  const state = useUpdateState()
  const [dismissed, setDismissed] = useState<string | null>(null)
  // An install that failed here or in Settings › Updates.
  const installFailed = useUpdateInstallFailed()
  /**
   * A download retry the person started: running, waiting for a check that was already running
   * (its end comes as the updater's next state), or failed before it could download again.
   */
  const [retry, setRetry] = useState<'none' | 'running' | 'waiting' | 'failed'>('none')
  const [busy, setBusy] = useState(false)
  // The check a retry waited for found the update: the retry goes on and downloads it.
  const resumeDownload = retry === 'waiting' && state.phase === 'available'

  // The retry is over once the updater moves on (a download, up to date, an update a retry that
  // did not wait for a check leaves to the person), or failed when the check it waits for (its own,
  // or one that was already running) ends in an error.
  if ((retry === 'waiting' || (retry === 'running' && !busy)) && state.phase === 'error') setRetry('failed')
  else if (retry !== 'none' && !resumeDownload && state.phase !== 'checking' && state.phase !== 'error') setRetry('none')

  useEffect(() => {
    if (!resumeDownload) return
    setRetry('running')
    setBusy(true)
    downloadUpdate()
      .catch(() => setRetry('failed'))
      .finally(() => setBusy(false))
  }, [resumeDownload])

  async function run(action: () => Promise<unknown>, onFail?: () => void) {
    setBusy(true)
    try {
      await action()
    } catch {
      onFail?.()
    } finally {
      setBusy(false)
    }
  }

  /** Checks again (the updater lets go of an update whose download failed), then downloads it. */
  async function retryDownload() {
    setRetry('running')
    const next = await checkForUpdates()
    if (next.phase === 'available') {
      await downloadUpdate()
      return
    }
    // `checking`: a check was already running; its end comes as the updater's next state.
    if (next.phase === 'checking') setRetry('waiting')
    else setRetry(next.phase === 'error' ? 'failed' : 'none')
  }

  if (state.phase === 'available') {
    const version = state.version
    if (isVersionDismissed(version) || (version && dismissed === version)) return null
    return (
      <div className="kition-update-pill kition-update-banner--info" role="status" data-testid="update-pill" data-phase="available">
        <Button
          variant="ghost"
          size="2xs"
          className="kition-update-pill__main"
          title={version ? t('updates.availableVersion', { version }) : t('updates.availableGeneric')}
          disabled={busy}
          onClick={() => void run(downloadUpdate)}
        >
          <Download size={14} aria-hidden="true" />
          <span className="kition-update-banner__label">
            {version ? t('updatesPage.update.actionDownload', { version }) : t('updates.download')}
          </span>
        </Button>
        {version ? (
          <Button
            variant="ghost"
            size="2xs"
            iconOnly
            title={t('updates.viewReleaseNotes')}
            onClick={() => void openExternalURL(releaseNotesURL(version))}
          >
            <FileText size={14} aria-hidden="true" />
            <span className="sr-only">{t('updates.viewReleaseNotes')}</span>
          </Button>
        ) : null}
        <Button
          variant="ghost"
          size="2xs"
          iconOnly
          title={t('updates.later')}
          onClick={() => {
            if (!version) return
            dismissVersion(version)
            setDismissed(version)
          }}
        >
          <X size={14} aria-hidden="true" />
          <span className="sr-only">{t('updates.later')}</span>
        </Button>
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
        <Button
          variant="ghost"
          size="2xs"
          className="kition-update-pill__main"
          title={state.version ? t('updates.readyToInstall', { version: state.version }) : undefined}
          disabled={busy}
          onClick={() => void run(installDownloadedUpdate)}
        >
          <RotateCw size={14} aria-hidden="true" />
          <span className="kition-update-banner__label">{t('updates.pillRestart')}</span>
        </Button>
      </div>
    )
  }

  const downloadFailed = state.phase === 'error' && state.phaseAtError === 'downloading'
  const retryShown = retry !== 'none' && (state.phase === 'checking' || state.phase === 'error')
  if (downloadFailed || retryShown || (state.phase === 'downloaded' && installFailed)) {
    const reason = state.phase === 'error'
      ? failureReason(t, state)
      : state.phase === 'downloaded' ? t('updatesPage.update.installFailed') : t('updatesPage.update.downloadFailed')
    return (
      <div className="kition-update-pill kition-update-banner--failed" role="status" data-testid="update-pill" data-phase="failed">
        <span className="kition-update-pill__text kition-update-banner__label" title={reason}>
          {t('updates.pillFailed')}
        </span>
        <span className="kition-update-pill__separator" aria-hidden="true" />
        <Button
          variant="link"
          size="2xs"
          disabled={busy || retry === 'running' || retry === 'waiting'}
          onClick={() => {
            if (state.phase !== 'downloaded') {
              void run(retryDownload, () => setRetry('failed'))
              return
            }
            void run(installDownloadedUpdate)
          }}
        >
          {t('updates.pillRetry')}
        </Button>
      </div>
    )
  }

  return null
}
