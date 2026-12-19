import { createDefaultDesktopSettings } from '@/services/desktopSettings'
import { useTranslation } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SwitchRow } from '@/features/settings/ui/rows'
import { useSettingsStore } from '@/features/settings/ui/useSettingsStore'

const defaults = createDefaultDesktopSettings().general

/** Settings › Advanced › Developer: debug logging. */
export function DeveloperSettings() {
  const { t } = useTranslation('settings')
  const store = useSettingsStore()

  if (store.loading) {
    return (
      <SettingsPage title={t('developer.paneTitle')} description={t('developer.paneDescription')}>
        <div className="settings-pane-loading">{t('developer.loading')}</div>
      </SettingsPage>
    )
  }

  return (
    <SettingsPage title={t('developer.paneTitle')} description={t('developer.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup title={t('developer.debugSection')}>
        <SwitchRow
          settingKey="general.debug"
          title={t('developer.debugTitle')}
          description={t('developer.debugDescription')}
          checked={store.settings.general.debug}
          onCheckedChange={(checked) => store.apply(
            'general.debug',
            (current) => ({ ...current, general: { ...current.general, debug: checked } }),
          )}
          defaultChecked={defaults.debug}
          error={store.errorOf('general.debug')}
        />
      </SettingsGroup>
    </SettingsPage>
  )
}
