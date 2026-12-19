import type { SettingsPageSearch } from './searchTypes'

export const agentsSearch: SettingsPageSearch = {
  page: 'agents',
  title: 'sections.agents.label',
  description: 'agents.paneDescription',
  keywords: 'search.keywords.agents',
  rows: [
    { row: 'agents.defaultAgent', title: 'agents.default', description: 'agents.defaultDescription' },
    { row: 'agents.kitEditMode', title: 'agent:kitEditMode.label', description: 'agents.kitEditModeDescription', keywords: 'search.keywords.kitEditMode' },
  ],
}
