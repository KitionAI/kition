import type { SettingsPageSearch } from './searchTypes'

export const notificationsSearch: SettingsPageSearch = {
  page: 'notifications',
  title: 'sections.notifications.label',
  description: 'notificationsPage.paneDescription',
  keywords: 'search.keywords.notifications',
  rows: [
    {
      row: 'notifications.systemNotifications',
      title: 'notificationsPage.systemNotifications',
      description: 'notificationsPage.systemNotificationsDescription',
      keywords: 'search.keywords.systemNotifications',
    },
    { row: 'notifications.sound', title: 'notificationsPage.sound', description: 'notificationsPage.soundDescription', keywords: 'search.keywords.sound' },
    { row: 'notifications.showTips', title: 'notificationsPage.showTips', description: 'notificationsPage.showTipsDescription', keywords: 'search.keywords.tips' },
  ],
}
