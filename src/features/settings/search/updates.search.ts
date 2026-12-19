import type { SettingsPageSearch } from './searchTypes'

export const updatesSearch: SettingsPageSearch = {
  page: 'updates',
  title: 'sections.updates.label',
  description: 'updatesPage.paneDescription',
  keywords: 'search.keywords.updates',
  rows: [
    { row: 'general.autoCheckUpdates', title: 'updatesPage.autoCheck', description: 'updatesPage.autoCheckDescription' },
    {
      row: 'general.updateBetaChannel',
      title: 'updatesPage.betaChannel',
      description: 'updatesPage.betaChannelDescription',
      keywords: 'search.keywords.betaChannel',
    },
  ],
}
