import type { SettingsPageSearch } from './searchTypes'

export const modelsSearch: SettingsPageSearch = {
  page: 'models',
  title: 'sections.models.label',
  description: 'models.paneDescription',
  keywords: 'search.keywords.models',
  rows: [
    { row: 'models.activeProvider', title: 'models.aiProvider', description: 'models.aiProviderDescription', keywords: 'search.keywords.aiProvider' },
    { row: 'providers.apiKey', title: 'models.apiKey', description: 'models.apiKeyDescription', keywords: 'search.keywords.apiKey' },
    { row: 'providers.baseUrl', title: 'models.baseUrl' },
    { row: 'providers.modelsPath', title: 'models.modelsEndpoint', description: 'models.modelsEndpointDescription' },
    { row: 'providers.authScheme', title: 'models.authScheme' },
    { row: 'providers.wireApi', title: 'models.wireApi' },
    { row: 'providers.reasoningEffort', title: 'models.reasoningEffort', keywords: 'search.keywords.reasoningEffort' },
    { row: 'providers.hostedWebSearchVersion', title: 'models.webSearchVersion' },
  ],
}
