import { useState } from 'react'
import type { TFunction } from 'i18next'
import { Button } from '@kition/tessera/ui'
import { checkForUpdates, downloadUpdate, setAutoCheckUpdates, setBetaChannel, type UpdateState } from '@/services/desktopUpdates'
import { installDownloadedUpdate, UpdateDownloadProgress, useUpdateInstallFailed, useUpdateState } from '@/features/updates/public'
import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { useTranslation } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { SwitchRow } from '@/features/settings/ui/rows'
import { useSettingsStore } from '@/features/settings/ui/useSettingsStore'

const defaults = createDefaultDesktopSettings().general

/** Settings › Updates: the version, Check now, and the only place for auto-check and the beta channel. */
export function UpdatesSettings() {
  const { t } = useTranslation('settings')
  const updateState = useUpdateState()
  const store = useSettingsStore()
  const general = store.settings.general
  const [lastCheckedAt, setLastCheckedAt] = useState<Date | null>(null)
  const [busy, setBusy] = useState(false)
  const [actionError, setActionError] = useState<string | undefined>(undefined)
  // An install that failed from the update pill shows here too.
  const installFailed = useUpdateInstallFailed() && updateState.phase === 'downloaded'

  async function run(action: () => Promise<unknown>, failed: string, onDone?: () => void) {
    setBusy(true)
    setActionError(undefined)
    try {
      await action()
      onDone?.()
    } catch (error) {
      setActionError(error instanceof Error && error.message ? error.message : failed)
    } finally {
      setBusy(false)
    }
  }

  return (
    <SettingsPage title={t('updatesPage.paneTitle')} description={t('updatesPage.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup>
        <SettingsRow
          title={t('updatesPage.version')}
          description={t('updatesPage.versionValue', { version: __APP_VERSION__ })}
        />
        <SettingsRow
          title={t('updatesPage.updates')}
          description={renderUpdateDescription(t, updateState, lastCheckedAt)}
          error={actionError ?? (installFailed ? t('updatesPage.update.installFailed') : undefined)}
        >
          {renderUpdateAction(t, updateState, {
            busy,
            onCheck: () => void run(checkForUpdates, t('updatesPage.update.checkFailed'), () => setLastCheckedAt(new Date())),
            onDownload: () => void run(downloadUpdate, t('updatesPage.update.downloadFailed')),
            onInstall: () => void run(installDownloadedUpdate, t('updatesPage.update.installFailed')),
          })}
        </SettingsRow>
      </SettingsGroup>
      <SettingsGroup>
        <SwitchRow
          settingKey="general.autoCheckUpdates"
          title={t('updatesPage.autoCheck')}
          description={t('updatesPage.autoCheckDescription')}
          checked={general.autoCheckUpdates}
          onCheckedChange={(checked) => store.apply(
            'general.autoCheckUpdates',
            (current) => ({ ...current, general: { ...current.general, autoCheckUpdates: checked } }),
            { effect: (state) => setAutoCheckUpdates(state.general.autoCheckUpdates) },
          )}
          defaultChecked={defaults.autoCheckUpdates}
          error={store.errorOf('general.autoCheckUpdates')}
        />
        <SwitchRow
          settingKey="general.updateBetaChannel"
          title={t('updatesPage.betaChannel')}
          description={t('updatesPage.betaChannelDescription')}
          checked={general.updateBetaChannel}
          onCheckedChange={(checked) => store.apply(
            'general.updateBetaChannel',
            (current) => ({ ...current, general: { ...current.general, updateBetaChannel: checked } }),
            {
              // What the other channel has is worth a look at once, also with automatic checks off.
              effect: async (state) => {
                await setBetaChannel(state.general.updateBetaChannel)
                await checkForUpdates()
              },
            },
          )}
          defaultChecked={defaults.updateBetaChannel}
          error={store.errorOf('general.updateBetaChannel')}
        />
      </SettingsGroup>
    </SettingsPage>
  )
}

function renderUpdateDescription(t: TFunction, state: UpdateState, lastCheckedAt: Date | null): string {
  switch (state.phase) {
    case 'unsupported':
      return state.reason === 'dev build'
        ? t('updatesPage.update.unsupportedDev')
        : t('updatesPage.update.unsupported')
    case 'checking':
      return t('updatesPage.update.checking')
    case 'available':
      return t('updatesPage.update.available', { version: state.version ?? '?' })
    case 'downloading':
      return t('updatesPage.update.downloading', { percent: Math.round(state.percent) })
    case 'downloaded':
      return t('updatesPage.update.downloaded', { version: state.version ?? '?' })
    case 'error':
      if (state.errorKind === 'network') return t('updates.errorNetwork')
      if (state.errorKind === 'verification') return t('updates.errorVerification')
      if (state.errorKind === 'disk') return t('updates.errorDisk')
      if (state.errorKind === 'rate-limit') return t('updates.errorRateLimit')
      return state.phaseAtError === 'downloading'
        ? t('updatesPage.update.downloadFailed')
        : t('updatesPage.update.checkFailed')
    case 'up-to-date':
    case 'idle':
    default:
      return lastCheckedAt
        ? t('updatesPage.update.upToDateChecked', { time: lastCheckedAt.toLocaleString() })
        : t('updatesPage.update.upToDate')
  }
}

function renderUpdateAction(
  t: TFunction,
  state: UpdateState,
  { busy, onCheck, onDownload, onInstall }: { busy: boolean; onCheck: () => void; onDownload: () => void; onInstall: () => void },
) {
  switch (state.phase) {
    case 'checking':
      return <Button size="md" variant="secondary" disabled>{t('updatesPage.update.actionChecking')}</Button>
    case 'available':
      return <Button size="md" variant="primary" disabled={busy} onClick={onDownload}>{t('updatesPage.update.actionDownload', { version: state.version ?? '?' })}</Button>
    case 'downloading':
      return (
        <UpdateDownloadProgress
          state={state}
          label={t('updatesPage.update.downloading', { percent: Math.round(state.percent) })}
        />
      )
    case 'downloaded':
      return <Button size="md" variant="primary" disabled={busy} onClick={onInstall}>{t('updatesPage.update.actionInstall')}</Button>
    case 'error':
      return <Button size="md" variant="secondary" disabled={busy} onClick={onCheck}>{t('updatesPage.update.actionRetry')}</Button>
    case 'unsupported':
      return null
    default:
      return <Button size="md" variant="secondary" disabled={busy} onClick={onCheck}>{t('updatesPage.update.actionCheck')}</Button>
  }
}
