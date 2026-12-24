import { normalizeTranslationTargetPreference } from '@/lib/translationLanguages'
import { deleteSecureValue, getSecureValue, setSecureValue } from '@/services/desktop'
import type {
  DesktopCodeFontFamily,
  DesktopAgentSettings,
  DesktopDisplaySettings,
  DesktopModelSettings,
  DesktopNotificationSettings,
  DesktopProviderConfig,
  DesktopProviderDescriptor,
  DesktopProviderKind,
  DesktopSettingsState,
  DesktopThemeMode,
  DesktopUiDensity,
} from '@/types/desktopSettings'
import { isLikelyTextGenerationModel } from '@/services/modelCapabilities'
import { normalizeShortcutBindings } from '@/services/appShortcuts'
import { detectBrowserLocale } from '@/i18n/storage'
import { DEFAULT_LOCALE } from '@/i18n/types'

const SETTINGS_STORAGE_KEY = 'kition.desktop.settings.v1'
const SETTINGS_BACKUP_STORAGE_KEY = 'kition.desktop.settings.backup.v1'
const THEME_BOOTSTRAP_STORAGE_KEY = 'kition.desktop.theme.bootstrap.v1'
const SETTINGS_UPDATED_EVENT = 'desktop-settings-updated'
const SYSTEM_THEME_MEDIA_QUERY = '(prefers-color-scheme: dark)'
const PROVIDER_SECRET_FIELDS = ['apiKey', 'accessToken', 'refreshToken'] as const

let removeSystemThemeListener: (() => void) | null = null

export const desktopProviderCatalog: DesktopProviderDescriptor[] = [
  {
    kind: 'kition_console',
    label: 'Kition Cloud',
    sublabel: 'Hosted AI',
    descriptor: 'Kition Cloud · hosted models',
    description: 'Use hosted models through your Kition Account. No separate API key is required, and usage is deducted from your Kition credits.',
    badge: 'Hosted Cloud',
    defaultBaseUrl: '',
    defaultModelsPath: '/models',
    authLabel: 'Kition Account',
  },
  {
    kind: 'openai',
    label: 'OpenAI',
    sublabel: 'GPT · Codex',
    descriptor: 'OpenAI · GPT models',
    description: 'Connect to the Responses API using an OpenAI API Key. Suitable for Codex-style agents, hosted web search, and tool calls.',
    badge: 'Responses',
    defaultBaseUrl: 'https://api.openai.com/v1',
    defaultModelsPath: '/models',
    authLabel: 'OpenAI API Key',
  },
  {
    kind: 'anthropic',
    label: 'Anthropic',
    sublabel: 'Claude',
    descriptor: 'Anthropic · Claude family',
    description: 'Connect to the Messages API using an Anthropic API Key. Supports Claude models with adaptive thinking, prompt caching, and the hosted web_search server tool.',
    badge: 'Messages',
    defaultBaseUrl: 'https://api.anthropic.com',
    defaultModelsPath: '/v1/models',
    authLabel: 'Anthropic API Key',
  },
  {
    kind: 'deepseek',
    label: 'DeepSeek',
    sublabel: 'Chat · Reasoning',
    descriptor: 'DeepSeek · chat and reasoning models',
    description: 'Connect to DeepSeek through its Anthropic-compatible Messages API using a DeepSeek API Key, the route DeepSeek Harness uses.',
    badge: 'Messages',
    defaultBaseUrl: 'https://api.deepseek.com/anthropic',
    defaultModelsPath: '/models',
    authLabel: 'DeepSeek API Key',
  },
  {
    kind: 'kimi',
    label: 'Kimi',
    sublabel: 'Moonshot AI',
    descriptor: 'Kimi · Moonshot AI models',
    description: 'Connect to the Moonshot AI OpenAI-compatible API using a Kimi API Key. Supports Kimi and Moonshot model families.',
    badge: 'OpenAI-compatible',
    defaultBaseUrl: 'https://api.moonshot.cn/v1',
    defaultModelsPath: '/models',
    authLabel: 'Kimi API Key',
  },
  {
    kind: 'custom',
    label: 'Custom',
    sublabel: 'Self-hosted',
    descriptor: 'Custom provider · self-hosted endpoint',
    description: 'Custom model URL, auth header, and models endpoint path. Suitable for private deployments or specialized gateways.',
    badge: 'Flexible',
    defaultBaseUrl: '',
    defaultModelsPath: '/models',
    authLabel: 'Token',
  },
]

const DENSITY_VALUES: ReadonlyArray<DesktopUiDensity> = ['comfortable', 'compact']
const CODE_FONT_FAMILY_VALUES: ReadonlyArray<DesktopCodeFontFamily> = [
  'JetBrains Mono',
  'Fira Code',
  'Menlo',
  'Consolas',
  'system-ui',
]
export function createDefaultDesktopDisplaySettings(): DesktopDisplaySettings {
  return {
    zoomLevel: 1,
    density: 'comfortable',
    codeFontFamily: 'JetBrains Mono',
    codeFontSize: 13,
    reduceMotion: false,
    showDocumentToolbar: false,
  }
}

export function createDefaultDesktopNotificationSettings(): DesktopNotificationSettings {
  return {
    systemNotifications: true,
    sound: false,
    showTips: true,
  }
}

export function normalizeProviderBaseURL(kind: DesktopProviderKind, baseUrl?: string) {
  const raw = String(baseUrl || '').trim()
  if (!raw) {
    return raw
  }

  try {
    const parsed = new URL(raw)
    // DeepSeek given a bare host goes through its Anthropic-compatible Messages path.
    if (kind === 'deepseek' && (!parsed.pathname || parsed.pathname === '/')) {
      parsed.pathname = '/anthropic'
      return parsed.toString().replace(/\/$/, '')
    }
    // OpenAI-compatible providers given a bare host need /v1 appended; an explicit path is kept as-is.
    if ((kind === 'openai' || kind === 'kimi' || kind === 'custom') && (!parsed.pathname || parsed.pathname === '/')) {
      parsed.pathname = '/v1'
      return parsed.toString().replace(/\/$/, '')
    }
    return raw.replace(/\/$/, '')
  } catch {
    return raw
  }
}

function createProviderConfig(kind: DesktopProviderKind): DesktopProviderConfig {
  const descriptor = desktopProviderCatalog.find((item) => item.kind === kind)!
  const messages = kind === 'anthropic' || kind === 'deepseek'
  // Moonshot serves only Chat Completions, not the Responses API.
  const wireApi: DesktopProviderConfig['wireApi'] = messages
    ? 'anthropic_messages'
    : kind === 'kimi' ? 'chat_completions' : 'responses'
  const authScheme: DesktopProviderConfig['authScheme'] = messages ? 'x-api-key' : 'bearer'
  // Empty: the header the scheme names (`X-API-Key`, else `Authorization`).
  const authHeader = kind === 'kition_console' ? 'Authorization' : ''
  return {
    kind,
    enabled: false,
    label: descriptor.label,
    baseUrl: descriptor.defaultBaseUrl,
    apiKey: '',
    accessToken: '',
    refreshToken: '',
    modelsPath: descriptor.defaultModelsPath,
    authHeader,
    authScheme,
    wireApi,
    reasoningEffort: 'medium',
    hostedWebSearchVersion: '20260209',
    disableResponseStorage: true,
    discoveredModels: [],
    lastSyncedAt: '',
  }
}

function createProviderMap() {
  return {
    openai: createProviderConfig('openai'),
    anthropic: createProviderConfig('anthropic'),
    deepseek: createProviderConfig('deepseek'),
    kimi: createProviderConfig('kimi'),
    custom: createProviderConfig('custom'),
    kition_console: createProviderConfig('kition_console'),
  } satisfies Record<DesktopProviderKind, DesktopProviderConfig>
}

function createDefaultModelSettings(): DesktopModelSettings {
  return {
    activeProvider: 'kition_console',
    selectedModelByProvider: {},
    preferredDefaultModel: '',
    preferredChatModel: '',
    preferredWritingModel: '',
  }
}

export function createDefaultDesktopSettings(): DesktopSettingsState {
  return {
    general: {
      // A fresh install follows the system's light or dark appearance; the person can pin either.
      theme: 'auto',
      // A fresh install speaks the system's language when Kition has it, English otherwise.
      // Existing on-disk preferences are preserved by loadDesktopSettings().
      language: detectBrowserLocale() ?? DEFAULT_LOCALE,
      translationTargetLanguage: 'auto',
      restoreWorkspaceOnLaunch: true,
      autoCheckUpdates: true,
      updateBetaChannel: false,
      shareUsageStats: true,
      debug: false,
    },
    display: createDefaultDesktopDisplaySettings(),
    agents: { defaultAgent: 'kition' },
    notifications: createDefaultDesktopNotificationSettings(),
    shortcuts: {},
    providers: createProviderMap(),
    models: createDefaultModelSettings(),
  }
}

/** The settings as stored now (another window may have changed them), applying and keeping nothing. */
async function readStoredDesktopSettings(): Promise<DesktopSettingsState> {
  const fallback = createDefaultDesktopSettings()
  const backup = loadDesktopSettingsBackup()
  const raw = await getSecureValue(SETTINGS_STORAGE_KEY)

  if (!raw) return normalizeDesktopSettings(backup || fallback)
  try {
    return normalizeDesktopSettings(JSON.parse(raw) as Partial<DesktopSettingsState>)
  } catch {
    return normalizeDesktopSettings(backup || fallback)
  }
}

export async function loadDesktopSettings() {
  const next = await readStoredDesktopSettings()
  persistDesktopSettingsBackup(next)
  persistDesktopThemeBootstrap(next.general.theme)
  applyDesktopDisplay(next.display)
  return hydrateDesktopProviderSecrets(next)
}

/** Settings › Notifications as stored now: what another window saved counts at once. */
export async function readStoredNotificationSettings(): Promise<DesktopNotificationSettings> {
  return (await readStoredDesktopSettings()).notifications
}

export async function saveDesktopSettings(
  settings: DesktopSettingsState,
  options?: { clearProviderSecrets?: DesktopProviderKind[] },
) {
  const normalized = normalizeDesktopSettings(settings)
  const hydrated = await hydrateDesktopProviderSecrets(normalized)
  const redacted = structuredClone(hydrated)

  await persistDesktopProviderSecrets(normalized, hydrated, redacted, options)
  await setSecureValue(SETTINGS_STORAGE_KEY, JSON.stringify(redacted))
  persistDesktopSettingsBackup(redacted)
  persistDesktopThemeBootstrap(redacted.general.theme)
  applyDesktopDisplay(hydrated.display)
  broadcastDesktopSettingsUpdated(hydrated)
  return hydrated
}

/**
 * Saves the app language (Settings › General › Language) from outside Settings: the language
 * picker of the first-launch screen. Every window then follows it, as from Settings.
 */
export async function saveDesktopLanguage(language: DesktopSettingsState['general']['language']) {
  const current = await loadDesktopSettings()
  if (current.general.language === language) return current
  return saveDesktopSettings({ ...current, general: { ...current.general, language } })
}

export function normalizeDesktopSettings(input?: Partial<DesktopSettingsState>): DesktopSettingsState {
  const fallback = createDefaultDesktopSettings()
  const providerMap = createProviderMap()
  const inputProviders = (input?.providers || {}) as Partial<Record<DesktopProviderKind, Partial<DesktopProviderConfig>>>
  const normalizedTheme = normalizeDesktopThemeMode(input?.general?.theme)

  for (const descriptor of desktopProviderCatalog) {
    const current = inputProviders[descriptor.kind]
    const discoveredModels = Array.isArray(current?.discoveredModels)
      ? Array.from(new Set(current.discoveredModels.map((model) => String(model || '').trim()).filter(Boolean)))
      : []
    providerMap[descriptor.kind] = {
      ...providerMap[descriptor.kind],
      ...(current || {}),
      kind: descriptor.kind,
      label: current?.label || descriptor.label,
      baseUrl: normalizeProviderBaseURL(descriptor.kind, current?.baseUrl ?? descriptor.defaultBaseUrl),
      modelsPath: current?.modelsPath ?? descriptor.defaultModelsPath,
      // Nobody chooses it: the default, never what an earlier version stored.
      authHeader: providerMap[descriptor.kind].authHeader,
      discoveredModels,
    }
  }

  const requestedActiveProvider = String(input?.models?.activeProvider || '').trim()
  const activeProvider = desktopProviderCatalog.some((item) => item.kind === requestedActiveProvider)
    ? requestedActiveProvider as DesktopProviderKind
    : fallback.models.activeProvider
  const selectedModelByProvider = {
    ...(input?.models?.selectedModelByProvider || {}),
  }
  const preferredModels = {
    preferredDefaultModel: input?.models?.preferredDefaultModel,
    preferredChatModel: input?.models?.preferredChatModel,
    preferredWritingModel: input?.models?.preferredWritingModel,
  }
  if (activeProvider === 'kition_console') {
    providerMap.kition_console.enabled = true
    const cloudModels = providerMap.kition_console.discoveredModels
    const selectedCloudModel = selectedModelByProvider.kition_console || ''
    if (selectedCloudModel && !cloudModels.includes(selectedCloudModel)) {
      delete selectedModelByProvider.kition_console
    }
    if (!selectedModelByProvider.kition_console) {
      const discoveredTextModel = cloudModels.find(isLikelyTextGenerationModel)
      if (discoveredTextModel) selectedModelByProvider.kition_console = discoveredTextModel
    }
  }

  return {
    general: {
      ...fallback.general,
      ...(input?.general || {}),
      theme: normalizedTheme,
      translationTargetLanguage: normalizeTranslationTargetPreference(input?.general?.translationTargetLanguage),
    },
    display: normalizeDesktopDisplay(input?.display),
    agents: { defaultAgent: normalizeDesktopAgentId(input?.agents?.defaultAgent) },
    notifications: normalizeDesktopNotifications(input?.notifications),
    shortcuts: normalizeShortcutBindings(input?.shortcuts),
    providers: providerMap,
    models: {
      ...fallback.models,
      ...(input?.models || {}),
      ...Object.fromEntries(Object.entries(preferredModels).filter(([, model]) => model !== undefined)),
      activeProvider,
      selectedModelByProvider,
    },
  }
}

function clamp(value: number, min: number, max: number) {
  if (!Number.isFinite(value)) {
    return min
  }
  return Math.min(max, Math.max(min, value))
}

function roundTo(value: number, step: number) {
  return Math.round(value / step) * step
}

/** The agents Kition knows; a stored id it does not know starts new conversations with Kition Agent. */
const desktopAgentIds: DesktopAgentSettings['defaultAgent'][] = ['kition', 'codex', 'codex-terminal', 'claude', 'gemini', 'grok']

function normalizeDesktopAgentId(id: unknown): DesktopAgentSettings['defaultAgent'] {
  return desktopAgentIds.find((known) => known === id) ?? 'kition'
}

function normalizeDesktopDisplay(input?: Partial<DesktopDisplaySettings>): DesktopDisplaySettings {
  const fallback = createDefaultDesktopDisplaySettings()
  const zoom = clamp(roundTo(Number(input?.zoomLevel ?? fallback.zoomLevel), 0.05), 0.85, 1.5)
  const codeSize = clamp(Math.round(Number(input?.codeFontSize ?? fallback.codeFontSize)), 12, 18)
  return {
    zoomLevel: Number(zoom.toFixed(2)),
    density: DENSITY_VALUES.includes(input?.density as DesktopUiDensity)
      ? (input!.density as DesktopUiDensity)
      : fallback.density,
    codeFontFamily: CODE_FONT_FAMILY_VALUES.includes(input?.codeFontFamily as DesktopCodeFontFamily)
      ? (input!.codeFontFamily as DesktopCodeFontFamily)
      : fallback.codeFontFamily,
    codeFontSize: codeSize,
    reduceMotion: Boolean(input?.reduceMotion ?? fallback.reduceMotion),
    showDocumentToolbar: Boolean(input?.showDocumentToolbar ?? fallback.showDocumentToolbar),
  }
}

function normalizeDesktopNotifications(input?: Partial<DesktopNotificationSettings>): DesktopNotificationSettings {
  const fallback = createDefaultDesktopNotificationSettings()
  return {
    systemNotifications: Boolean(input?.systemNotifications ?? fallback.systemNotifications),
    sound: Boolean(input?.sound ?? fallback.sound),
    showTips: Boolean(input?.showTips ?? fallback.showTips),
  }
}

export function applyDesktopDisplay(display: DesktopDisplaySettings) {
  if (typeof document === 'undefined') {
    return
  }
  const root = document.documentElement
  root.style.setProperty('--app-zoom', String(display.zoomLevel))
  root.style.setProperty('--app-code-font-family', display.codeFontFamily)
  root.style.setProperty('--app-code-font-size', `${display.codeFontSize}px`)
  root.dataset.density = display.density
  if (display.reduceMotion) {
    root.dataset.reduceMotion = '1'
  } else {
    delete root.dataset.reduceMotion
  }
}

export function applyDesktopAppearance(themeMode: DesktopThemeMode | string | undefined) {
  const normalizedThemeMode = normalizeDesktopThemeMode(themeMode)
  const resolvedTheme = resolveDesktopTheme(normalizedThemeMode)
  applyThemeToRoot(normalizedThemeMode, resolvedTheme)
  bindSystemThemeListener(normalizedThemeMode)
}

function resolveDesktopTheme(themeMode: DesktopThemeMode) {
  if (themeMode === 'auto') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
  }
  return themeMode
}

export function subscribeDesktopSettingsUpdated(handler: (settings: DesktopSettingsState) => void) {
  const listener = ((event: Event) => {
    const detail = (event as CustomEvent<DesktopSettingsState>).detail
    if (detail) {
      handler(normalizeDesktopSettings(detail))
    }
  }) as EventListener

  window.addEventListener(SETTINGS_UPDATED_EVENT, listener)
  return () => window.removeEventListener(SETTINGS_UPDATED_EVENT, listener)
}

function broadcastDesktopSettingsUpdated(settings: DesktopSettingsState) {
  window.dispatchEvent(new CustomEvent(SETTINGS_UPDATED_EVENT, { detail: settings }))
}

function normalizeDesktopThemeMode(themeMode?: string): DesktopThemeMode {
  if (themeMode === 'dark' || themeMode === 'light' || themeMode === 'auto') {
    return themeMode
  }

  return 'auto'
}

function buildProviderSecretStorageKey(
  kind: DesktopProviderKind,
  field: (typeof PROVIDER_SECRET_FIELDS)[number],
) {
  return `desktop.provider.${kind}.${field}.v1`
}

async function hydrateDesktopProviderSecrets(settings: DesktopSettingsState) {
  const next = structuredClone(settings)

  await Promise.all(
    (Object.keys(next.providers) as DesktopProviderKind[]).flatMap((kind) =>
      PROVIDER_SECRET_FIELDS.map(async (field) => {
        const key = buildProviderSecretStorageKey(kind, field)
        const persistedSecret = await getSecureValue(key).catch(() => '')
        const inlineSecret = String(next.providers[kind][field] || '')
        const resolvedSecret = persistedSecret || inlineSecret

        next.providers[kind][field] = resolvedSecret

        if (resolvedSecret && !persistedSecret && inlineSecret) {
          await setSecureValue(key, resolvedSecret).catch(() => {})
        }
      }),
    ),
  )

  return next
}

async function persistDesktopProviderSecrets(
  normalized: DesktopSettingsState,
  hydrated: DesktopSettingsState,
  redacted: DesktopSettingsState,
  options?: { clearProviderSecrets?: DesktopProviderKind[] },
) {
  const clearProviderKinds = new Set(options?.clearProviderSecrets || [])

  await Promise.all(
    (Object.keys(hydrated.providers) as DesktopProviderKind[]).flatMap((kind) =>
      PROVIDER_SECRET_FIELDS.map(async (field) => {
        const key = buildProviderSecretStorageKey(kind, field)
        const provider = hydrated.providers[kind]
        const requestedProvider = normalized.providers[kind]
        const requestedValue = String(requestedProvider[field] || '')
        const persistedSecret = await getSecureValue(key).catch(() => '')
        const shouldDelete = clearProviderKinds.has(kind) && !requestedValue

        if (requestedValue) {
          await setSecureValue(key, requestedValue)
          provider[field] = requestedValue
        } else if (shouldDelete) {
          await deleteSecureValue(key).catch(() => {})
          provider[field] = ''
        } else if (persistedSecret) {
          provider[field] = persistedSecret
        }

        redacted.providers[kind][field] = ''
      }),
    ),
  )
}

function bindSystemThemeListener(themeMode: DesktopThemeMode) {
  removeSystemThemeListener?.()
  removeSystemThemeListener = null

  if (themeMode !== 'auto' || typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return
  }

  const mediaQuery = window.matchMedia(SYSTEM_THEME_MEDIA_QUERY)
  const legacyMediaQuery = mediaQuery as MediaQueryList & {
    addListener?: (listener: (event: MediaQueryListEvent) => void) => void
    removeListener?: (listener: (event: MediaQueryListEvent) => void) => void
  }
  const handleChange = () => {
    if (document.documentElement.dataset.desktopThemeMode !== 'auto') {
      return
    }

    const resolvedTheme = resolveDesktopTheme('auto')
    applyThemeToRoot('auto', resolvedTheme)
  }

  if ('addEventListener' in mediaQuery) {
    mediaQuery.addEventListener('change', handleChange)
    removeSystemThemeListener = () => mediaQuery.removeEventListener('change', handleChange)
    return
  }

  legacyMediaQuery.addListener?.(handleChange)
  removeSystemThemeListener = () => legacyMediaQuery.removeListener?.(handleChange)
}

function applyThemeToRoot(themeMode: DesktopThemeMode, resolvedTheme: 'light' | 'dark') {
  const root = document.documentElement
  beginThemeTransition(root)
  root.dataset.desktopThemeMode = themeMode
  root.dataset.desktopTheme = resolvedTheme
  root.classList.toggle('dark', resolvedTheme === 'dark')
  root.style.colorScheme = resolvedTheme
}

function beginThemeTransition(root: HTMLElement) {
  root.classList.add('theme-transitioning')

  const nextFrame = typeof window !== 'undefined' && typeof window.requestAnimationFrame === 'function'
    ? window.requestAnimationFrame.bind(window)
    : (callback: FrameRequestCallback) => window.setTimeout(() => callback(Date.now()), 16)

  nextFrame(() => {
    nextFrame(() => {
      root.classList.remove('theme-transitioning')
    })
  })
}

function persistDesktopThemeBootstrap(themeMode: DesktopThemeMode) {
  if (typeof window === 'undefined' || !window.localStorage) {
    return
  }
  try {
    window.localStorage.setItem(THEME_BOOTSTRAP_STORAGE_KEY, themeMode)
  } catch {
    // The secure settings store remains authoritative when localStorage is unavailable.
  }
}

function loadDesktopSettingsBackup() {
  if (typeof window === 'undefined' || !window.localStorage) {
    return null
  }

  try {
    const raw = window.localStorage.getItem(SETTINGS_BACKUP_STORAGE_KEY)
    if (!raw) {
      return null
    }
    return JSON.parse(raw) as Partial<DesktopSettingsState>
  } catch {
    return null
  }
}

function persistDesktopSettingsBackup(settings: Partial<DesktopSettingsState>) {
  if (typeof window === 'undefined' || !window.localStorage) {
    return
  }

  try {
    window.localStorage.setItem(SETTINGS_BACKUP_STORAGE_KEY, JSON.stringify(settings))
  } catch {
    // Ignore backup persistence failures and continue using the secure store copy.
  }
}
