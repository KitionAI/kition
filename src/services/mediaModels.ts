import { getAIModels } from '@/api/models'
import { loadDesktopSettings } from '@/services/desktopSettings'
import { unwrapArrayResponse } from '@/lib/api'
import type { AIModel, ModelCapability, RuntimeWritingModel } from '@/types'
import type {
  DesktopProviderConfig,
  DesktopProviderKind,
  DesktopSettingsState,
} from '@/types/desktopSettings'
import { isLikelyTextGenerationModel, supportsDiscoveredDesktopModelCapability } from '@/services/modelCapabilities'

export { supportsDiscoveredDesktopModelCapability } from '@/services/modelCapabilities'

type MediaModelOption = {
  value: string
  label: string
  modelName: string
  provider: string
  source: 'backend' | 'desktop'
  aiModelId?: number
  isDefault?: boolean
  providerKind?: DesktopProviderKind
  runtimeModel?: RuntimeWritingModel
}

const desktopCapabilityMap: Record<DesktopProviderKind, ModelCapability[]> = {
  anthropic: ['text', 'image', 'vision'],
  openai: ['text', 'image', 'vision', 'video', 'audio'],
  // DeepSeek serves text-only chat/reasoning models (deepseek-chat,
  // deepseek-reasoner); it does not offer image, vision, audio, or video.
  deepseek: ['text'],
  // Kimi is configured here for text agents. Media generation remains hidden
  // until the runtime contract exposes provider-specific media capabilities.
  kimi: ['text'],
  custom: ['text', 'image', 'vision', 'video', 'audio'],
  // Hosted Kition Cloud proxy: text + image + vision. Video is intentionally
  // excluded — the console does not yet proxy video generation, so exposing it
  // here would just produce `video_not_supported_in_cloud` errors at runtime.
  kition_console: ['text', 'image', 'vision'],
}

export const buildDesktopRuntimeModel = (
  kind: DesktopProviderKind,
  provider: DesktopProviderConfig,
  modelName: string,
): RuntimeWritingModel => ({
  provider_type: kind,
  provider_label: provider.label,
  model_name: modelName,
  base_url: provider.baseUrl,
  api_key: provider.apiKey,
  access_token: provider.accessToken || undefined,
  auth_header: provider.authHeader || undefined,
  auth_scheme: provider.authScheme,
  wire_api: provider.wireApi,
  reasoning_effort: provider.reasoningEffort,
  hosted_web_search_version: provider.hostedWebSearchVersion,
  disable_response_storage: provider.disableResponseStorage,
})

export function canUseDesktopProvider(
  kind: DesktopProviderKind,
  provider: DesktopProviderConfig,
): boolean {
  if (!provider.enabled) return false
  if (kind === 'kition_console') return Boolean(provider.baseUrl && provider.accessToken)
  return Boolean(provider.baseUrl && (provider.apiKey || provider.accessToken))
}

/**
 * The person's own provider that can answer now, with the model it answers with: the one in use when
 * it is their own, else the first that has a key and a model. `null` when none has; Kition Cloud is
 * never it.
 */
export function findOwnTextProvider(settings: DesktopSettingsState): { kind: DesktopProviderKind; modelName: string } | null {
  const inUse = settings.models.activeProvider
  const others = (Object.keys(settings.providers) as DesktopProviderKind[]).filter((kind) => kind !== inUse)
  for (const kind of [inUse, ...others]) {
    const provider = settings.providers[kind]
    if (kind === 'kition_console' || !provider || !canUseDesktopProvider(kind, provider)) continue
    const modelName = settings.models.selectedModelByProvider[kind] || provider.discoveredModels?.find(isLikelyTextGenerationModel)
    if (modelName) return { kind, modelName }
  }
  return null
}

/** The image model a Kition Cloud request names when the account lists none; Kition Cloud ignores it. */
const KITION_CLOUD_IMAGE_MODEL = 'image'

export function resolvePreferredDesktopMediaModel(
  settings: DesktopSettingsState,
  capability: ModelCapability,
): RuntimeWritingModel | undefined {
  const activeProvider = settings.models.activeProvider
  const providerOrder = [
    activeProvider,
    ...Object.keys(settings.providers).filter((kind) => kind !== activeProvider),
  ] as DesktopProviderKind[]

  for (const kind of providerOrder) {
    const provider = settings.providers[kind]
    if (!provider || !desktopCapabilityMap[kind].includes(capability)) continue
    if (!canUseDesktopProvider(kind, provider)) continue

    const selectedModel = settings.models.selectedModelByProvider[kind]
    const candidates = [selectedModel, ...(provider.discoveredModels || [])]
      .filter((candidate): candidate is string => Boolean(candidate))
    const modelName = candidates.find((candidate, index) => (
      candidates.indexOf(candidate) === index
      && supportsDiscoveredDesktopModelCapability(candidate, capability)
    ))
    if (modelName) return buildDesktopRuntimeModel(kind, provider, modelName)
    // Kition Cloud makes images with the model it chooses and ignores the one a request names,
    // so a signed-in account makes images even when no listed model is named as an image model.
    if (kind === 'kition_console' && capability === 'image') {
      return buildDesktopRuntimeModel(kind, provider, selectedModel || provider.discoveredModels?.[0] || KITION_CLOUD_IMAGE_MODEL)
    }
  }

  return undefined
}

