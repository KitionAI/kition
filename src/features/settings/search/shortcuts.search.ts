import type { SettingsPageSearch } from './searchTypes'

export const shortcutsSearch: SettingsPageSearch = {
  page: 'shortcuts',
  title: 'sections.shortcuts.label',
  description: 'shortcuts.paneDescription',
  keywords: 'search.keywords.shortcuts',
  rows: [
    { row: 'shortcuts.commandPalette', title: 'shortcuts.items.commandPalette.title', description: 'shortcuts.items.commandPalette.description' },
    { row: 'shortcuts.newDocument', title: 'shortcuts.items.newDocument.title', description: 'shortcuts.items.newDocument.description' },
    { row: 'shortcuts.openWorkspace', title: 'shortcuts.items.openWorkspace.title', description: 'shortcuts.items.openWorkspace.description' },
    { row: 'shortcuts.closeTab', title: 'shortcuts.items.closeTab.title', description: 'shortcuts.items.closeTab.description' },
    { row: 'shortcuts.help', title: 'shortcuts.items.help.title', description: 'shortcuts.items.help.description' },
    { row: 'shortcuts.toggleFullscreen', title: 'shortcuts.items.toggleFullscreen.title', description: 'shortcuts.items.toggleFullscreen.description' },
    { row: 'shortcuts.reloadWindow', title: 'shortcuts.items.reloadWindow.title', description: 'shortcuts.items.reloadWindow.description' },
  ],
}
