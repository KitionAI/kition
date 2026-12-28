import { discoverProviderModels } from '@/api/desktop'
import { loadDesktopSettings, saveDesktopSettings } from '@/services/desktopSettings'
import { isLikelyTextGenerationModel } from '@/services/modelCapabilities'
import type { DesktopProviderKind, DesktopSettingsState } from '@/types/desktopSettings'

/** The Claude model Kition picks when the account lists it and none is chosen yet. */
const DEFAULT_ANTHROPIC_MODEL = 'claude-opus-5'

function normalizeDiscoveredModels(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  return Array.from(new Set(value.map((model) => String(model || '').trim()).filter(Boolean)))
}

function resolveDiscoveredProviderBaseURL(
  currentBaseURL: string,
  modelsPath: string,
  endpoint: unknown,
) {
  if (currentBaseURL.trim()) return currentBaseURL
  const discoveredEndpoint = String(endpoint || '').trim()
  if (!discoveredEndpoint) return ''

  try {
    const url = new URL(discoveredEndpoint)
    const normalizedModelsPath = `/${String(modelsPath || '/models').replace(/^\/+|\/+$/g, '')}`
    if (url.pathname.endsWith(normalizedModelsPath)) {
      url.pathname = url.pathname.slice(0, -normalizedModelsPath.length) || '/'
    }
    url.search = ''
    url.hash = ''
    return url.toString().replace(/\/$/, '')
  } catch {
    return ''
  }
}

/** Whether something is stored to sign in to the provider with. */
function hasCredentials(settings: DesktopSettingsState, kind: DesktopProviderKind) {
  const provider = settings.providers[kind]
  return Boolean(provider.apiKey || provider.accessToken)
}

/**
 * Lists the models of `kind`, asked as `asked` says, and keeps them, which makes the provider one that
 * can be used; `activateProvider` also puts it in use. The answer can take long: it is kept with the
 * settings as they are then, so nothing the person changed meanwhile is taken back.
 */
export async function syncProviderModelCatalog(
  asked: DesktopSettingsState,
  kind: DesktopProviderKind,
  emptyMessage: string,
  activateProvider: boolean,
) {
  const provider = asked.providers[kind]
  const listingBaseUrl = kind === 'deepseek'
    ? provider.baseUrl.replace(/\/anthropic\/?$/, '')
    : provider.baseUrl
  const response = await discoverProviderModels({
    provider_type: kind,
    base_url: listingBaseUrl || undefined,
    api_key: provider.apiKey || undefined,
    access_token: provider.accessToken || undefined,
    models_path: provider.modelsPath || undefined,
    auth_header: provider.authHeader || undefined,
    auth_scheme: provider.authScheme,
  })
  const models = normalizeDiscoveredModels(response?.models)
  if (!models.length) throw new Error(emptyMessage)

  const settings = await loadDesktopSettings()
  // Disconnected, or signed out, while its models were listed: it stays so.
  if (hasCredentials(asked, kind) && !hasCredentials(settings, kind)) return settings
  // Another provider was put in use meanwhile: that one stays in use.
  const activates = activateProvider && settings.models.activeProvider === asked.models.activeProvider
  const current = settings.providers[kind]
  const discoveredBaseURL = kind === 'kition_console'
    ? resolveDiscoveredProviderBaseURL(current.baseUrl, current.modelsPath, response?.endpoint)
    : current.baseUrl

  const selectedModelByProvider = { ...settings.models.selectedModelByProvider }
  const currentSelection = selectedModelByProvider[kind] || ''
  const fallbackSelection = kind === 'kition_console'
    ? models.find(isLikelyTextGenerationModel) || ''
    : kind === 'anthropic' && models.includes(DEFAULT_ANTHROPIC_MODEL)
      ? DEFAULT_ANTHROPIC_MODEL
      : models[0]
  const currentSelectionIsUsable = Boolean(
    currentSelection
    && models.includes(currentSelection)
    && (kind !== 'kition_console' || isLikelyTextGenerationModel(currentSelection)),
  )
  if (!currentSelectionIsUsable) {
    if (fallbackSelection) selectedModelByProvider[kind] = fallbackSelection
    else delete selectedModelByProvider[kind]
  }
  const selectedModel = selectedModelByProvider[kind] || fallbackSelection
  const nextModels = {
    ...settings.models,
    activeProvider: activates ? kind : settings.models.activeProvider,
    selectedModelByProvider,
  }
  if (activates && selectedModel) {
    nextModels.preferredDefaultModel = !settings.models.preferredDefaultModel || !models.includes(settings.models.preferredDefaultModel)
      ? selectedModel
      : settings.models.preferredDefaultModel
    nextModels.preferredChatModel = !settings.models.preferredChatModel || !models.includes(settings.models.preferredChatModel)
      ? selectedModel
      : settings.models.preferredChatModel
    nextModels.preferredWritingModel = !settings.models.preferredWritingModel || !models.includes(settings.models.preferredWritingModel)
      ? selectedModel
      : settings.models.preferredWritingModel
  }

  return saveDesktopSettings({
    ...settings,
    providers: {
      ...settings.providers,
      [kind]: {
        ...current,
        baseUrl: discoveredBaseURL,
        enabled: true,
        discoveredModels: models,
        lastSyncedAt: response.fetched_at || new Date().toISOString(),
      },
    },
    models: nextModels,
  })
}
