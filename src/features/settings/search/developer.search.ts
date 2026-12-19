import type { SettingsPageSearch } from './searchTypes'

export const developerSearch: SettingsPageSearch = {
  page: 'developer',
  title: 'sections.developer.label',
  description: 'developer.paneDescription',
  keywords: 'search.keywords.developer',
  rows: [
    { row: 'general.debug', title: 'developer.debugTitle', description: 'developer.debugDescription', keywords: 'search.keywords.debug' },
  ],
}
