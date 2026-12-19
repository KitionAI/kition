import { createDefaultDesktopNotificationSettings } from '@/services/desktopSettings'
import type { DesktopNotificationSettings } from '@/types/desktopSettings'
import { useTranslation } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SwitchRow } from '@/features/settings/ui/rows'
import { useSettingsStore } from '@/features/settings/ui/useSettingsStore'

const defaults = createDefaultDesktopNotificationSettings()

/** Settings › Notifications: what Kition does when an agent finishes or needs approval, and tips. */
export function NotificationsSettings() {
  const { t } = useTranslation('settings')
  const store = useSettingsStore()
  const notifications = store.settings.notifications

  function set(field: keyof DesktopNotificationSettings, value: boolean) {
    store.apply(`notifications.${field}`, (current) => ({ ...current, notifications: { ...current.notifications, [field]: value } }))
  }

  return (
    <SettingsPage title={t('notificationsPage.paneTitle')} description={t('notificationsPage.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup title={t('notificationsPage.agentsSection')}>
        <SwitchRow
          settingKey="notifications.systemNotifications"
          title={t('notificationsPage.systemNotifications')}
          description={t('notificationsPage.systemNotificationsDescription')}
          checked={notifications.systemNotifications}
          onCheckedChange={(checked) => set('systemNotifications', checked)}
          defaultChecked={defaults.systemNotifications}
          error={store.errorOf('notifications.systemNotifications')}
        />
        <SwitchRow
          settingKey="notifications.sound"
          title={t('notificationsPage.sound')}
          description={t('notificationsPage.soundDescription')}
          checked={notifications.sound}
          onCheckedChange={(checked) => set('sound', checked)}
          defaultChecked={defaults.sound}
          error={store.errorOf('notifications.sound')}
        />
      </SettingsGroup>
      <SettingsGroup title={t('notificationsPage.tipsSection')}>
        <SwitchRow
          settingKey="notifications.showTips"
          title={t('notificationsPage.showTips')}
          description={t('notificationsPage.showTipsDescription')}
          checked={notifications.showTips}
          onCheckedChange={(checked) => set('showTips', checked)}
          defaultChecked={defaults.showTips}
          error={store.errorOf('notifications.showTips')}
        />
      </SettingsGroup>
    </SettingsPage>
  )
}
