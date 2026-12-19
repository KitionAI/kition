import type { SettingsPageSearch } from './searchTypes'

export const privacySearch: SettingsPageSearch = {
  page: 'privacy',
  title: 'sections.privacy.label',
  description: 'privacy.paneDescription',
  keywords: 'search.keywords.privacy',
  rows: [
    {
      row: 'general.shareUsageStats',
      title: 'privacy.shareUsageStats',
      description: 'privacy.shareUsageStatsDescription',
      keywords: 'search.keywords.usageStats',
    },
  ],
}
