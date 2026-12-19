import { SupportAndTrustSettings } from '@/features/support/public'
import { useUpdateState } from '@/features/updates/public'
import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { useTranslation } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SwitchRow } from '@/features/settings/ui/rows'
import { useSettingsStore } from '@/features/settings/ui/useSettingsStore'

const defaults = createDefaultDesktopSettings().general

/** Settings › Privacy: the anonymous usage id, a redacted diagnostics copy, and the privacy policy. */
export function PrivacySettings() {
  const { t } = useTranslation('settings')
  const store = useSettingsStore()
  const updateState = useUpdateState()
  return (
    <SettingsPage title={t('privacy.paneTitle')} description={t('privacy.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup>
        <SwitchRow
          settingKey="general.shareUsageStats"
          title={t('privacy.shareUsageStats')}
          description={t('privacy.shareUsageStatsDescription')}
          checked={store.settings.general.shareUsageStats}
          onCheckedChange={(checked) => store.apply(
            'general.shareUsageStats',
            (current) => ({ ...current, general: { ...current.general, shareUsageStats: checked } }),
          )}
          defaultChecked={defaults.shareUsageStats}
          error={store.errorOf('general.shareUsageStats')}
        />
      </SettingsGroup>
      <SupportAndTrustSettings
        parts={['privacy']}
        appVersion={__APP_VERSION__}
        appCommit={__APP_COMMIT__}
        buildIdentity={__APP_BUILD_IDENTITY__}
        builtAt={__APP_BUILD_AT__}
        updateState={updateState}
      />
    </SettingsPage>
  )
}
