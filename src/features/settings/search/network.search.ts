import type { SettingsPageSearch } from './searchTypes'

export const networkSearch: SettingsPageSearch = {
  page: 'network',
  title: 'sections.network.label',
  description: 'network.description',
  keywords: 'search.keywords.network',
  rows: [
    { row: 'proxy.enabled', title: 'network.proxy.enableTitle', description: 'network.proxy.enableDescription', keywords: 'search.keywords.proxy' },
    { row: 'proxy.scheme', title: 'network.proxy.schemeLabel', keywords: 'search.keywords.proxy' },
    { row: 'proxy.host', title: 'network.proxy.hostLabel', keywords: 'search.keywords.proxy' },
    { row: 'proxy.port', title: 'network.proxy.portLabel', keywords: 'search.keywords.proxy' },
    { row: 'proxy.username', title: 'network.proxy.usernameLabel', keywords: 'search.keywords.proxy' },
    { row: 'proxy.password', title: 'network.proxy.passwordLabel', description: 'network.proxy.passwordHelp', keywords: 'search.keywords.proxy' },
    { row: 'proxy.noProxy', title: 'network.proxy.noProxyLabel', description: 'network.proxy.noProxyHint', keywords: 'search.keywords.proxy' },
  ],
}
