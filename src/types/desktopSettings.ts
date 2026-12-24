import type { TranslationTargetPreference } from '@/lib/translationLanguages'
import type { Locale } from '@/i18n/types'
import type { AgentAgentsAgentId } from '@/api/generated/agent-agents'

export type DesktopThemeMode = 'auto' | 'light' | 'dark'

export type DesktopProviderKind = 'openai' | 'anthropic' | 'deepseek' | 'kimi' | 'custom' | 'kition_console'

/** How much room the sidebar, the tabs and the AI Chat panel give each item (`--density-*` tokens). */
export type DesktopUiDensity = 'comfortable' | 'compact'
export type DesktopCodeFontFamily =
  | 'JetBrains Mono'
  | 'Fira Code'
  | 'Menlo'
  | 'Consolas'
  | 'system-ui'

type CustomProviderAuthScheme = 'bearer' | 'raw' | 'x-api-key'
type CustomProviderWireAPI = 'responses' | 'chat_completions' | 'anthropic_messages'
type CustomProviderReasoningEffort = 'minimal' | 'low' | 'medium' | 'high' | 'xhigh' | 'max'
type HostedWebSearchVersion = '20260209' | '20250305'

interface DesktopGeneralSettings {
  theme: DesktopThemeMode
  language: Locale
  /** Default target for selection translation; `auto` follows the app language. */
  translationTargetLanguage: TranslationTargetPreference
  restoreWorkspaceOnLaunch: boolean
  autoCheckUpdates: boolean
  updateBetaChannel: boolean
  /** Update checks and sign-in carry an anonymous install id. */
  shareUsageStats: boolean
  debug: boolean
}

export interface DesktopDisplaySettings {
  zoomLevel: number
  density: DesktopUiDensity
  codeFontFamily: DesktopCodeFontFamily
  codeFontSize: number
  reduceMotion: boolean
  /** Show the document formatting toolbar above the editor. Off by default. */
  showDocumentToolbar: boolean
}

export interface DesktopAgentSettings {
  /** The agent new conversations start with: Kition Agent, or one installed on this computer. */
  defaultAgent: AgentAgentsAgentId
}

/** What Kition does when an agent finishes or needs approval, and whether tips are shown. */
export interface DesktopNotificationSettings {
  /** A system notification when an agent finishes or needs approval. */
  systemNotifications: boolean
  /** A short sound when an agent finishes or needs approval. */
  sound: boolean
  /** Tips at quiet moments (the proactive gate). */
  showTips: boolean
}

/**
 * The shortcuts the person changed, by the id of the app shortcut (`src/services/appShortcuts.ts`):
 * a combo written as `Mod+Shift+K`. A shortcut not named here has its default.
 */
export type DesktopShortcutBindings = Partial<Record<string, string>>

export interface DesktopProviderConfig {
  kind: DesktopProviderKind
  enabled: boolean
  label: string
  baseUrl: string
  apiKey: string
  accessToken: string
  refreshToken: string
  modelsPath: string
  authHeader: string
  authScheme: CustomProviderAuthScheme
  wireApi: CustomProviderWireAPI
  reasoningEffort: CustomProviderReasoningEffort
  hostedWebSearchVersion: HostedWebSearchVersion
  disableResponseStorage: boolean
  discoveredModels: string[]
  lastSyncedAt: string
}

export interface DesktopModelSettings {
  activeProvider: DesktopProviderKind
  selectedModelByProvider: Partial<Record<DesktopProviderKind, string>>
  preferredDefaultModel: string
  preferredChatModel: string
  preferredWritingModel: string
}

export interface DesktopSettingsState {
  general: DesktopGeneralSettings
  display: DesktopDisplaySettings
  agents: DesktopAgentSettings
  notifications: DesktopNotificationSettings
  shortcuts: DesktopShortcutBindings
  providers: Record<DesktopProviderKind, DesktopProviderConfig>
  models: DesktopModelSettings
}

export interface DesktopProviderDescriptor {
  kind: DesktopProviderKind
  label: string         // short display name, e.g. 'OpenAI'
  sublabel: string      // short qualifier shown next to label, e.g. 'GPT · Codex'; no model version, it goes out of date
  descriptor: string    // one-line subtitle for the provider editor header, e.g. 'OpenAI · GPT models'
  description: string
  badge: string
  defaultBaseUrl: string
  defaultModelsPath: string
  authLabel: string
}

export interface DiscoverProviderModelsPayload {
  provider_type: DesktopProviderKind
  base_url?: string
  api_key?: string
  access_token?: string
  models_path?: string
  auth_header?: string
  auth_scheme?: CustomProviderAuthScheme
}

export interface DiscoverProviderModelsResponse {
  provider_type: DesktopProviderKind
  endpoint: string
  models: string[]
  fetched_at: string
}
