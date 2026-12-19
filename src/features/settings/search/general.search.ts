import type { SettingsPageSearch } from './searchTypes'

export const generalSearch: SettingsPageSearch = {
  page: 'general',
  title: 'sections.general.label',
  description: 'general.paneDescription',
  keywords: 'search.keywords.general',
  rows: [
    { row: 'general.language', title: 'language.label', description: 'language.description', keywords: 'search.keywords.language' },
    {
      row: 'general.translationTargetLanguage',
      title: 'language.translationTarget.label',
      description: 'language.translationTarget.description',
      keywords: 'search.keywords.translationTarget',
    },
    { row: 'general.restoreWorkspaceOnLaunch', title: 'general.restoreWorkspaceOnLaunch', keywords: 'search.keywords.restoreWorkspace' },
    { row: 'general.confirmBeforeQuit', title: 'general.confirmBeforeQuit', keywords: 'search.keywords.confirmBeforeQuit' },
  ],
}
