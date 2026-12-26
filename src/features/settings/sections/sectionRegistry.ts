import {
  BellIcon as Bell,
  BlocksIcon as Blocks,
  BotIcon as Bot,
  CableIcon as Cable,
  CircleUserRoundIcon as CircleUserRound,
  CodeXmlIcon as Code2,
  DatabaseIcon as Database,
  DownloadIcon as Download,
  InfoIcon as Info,
  KeyboardIcon as Keyboard,
  LifeBuoyIcon as LifeBuoy,
  MonitorIcon as Monitor,
  NetworkIcon as Network,
  PuzzleIcon as Puzzle,
  SettingsIcon as Settings,
  ShieldCheckIcon as ShieldCheck,
  TerminalIcon as Terminal,
} from '@kition/tessera/icons/react'

/**
 * The settings pages in navigation order: the group each one is in, and every setting (`settingKey`)
 * its rows show. A setting has one row in all of Settings (`settingsRegistry.spec.ts` checks it);
 * every other place that changes it links here.
 */
export const settingsSections = [
  {
    key: 'general',
    icon: Settings,
    group: 'top',
    settingKeys: ['general.language', 'general.translationTargetLanguage', 'general.restoreWorkspaceOnLaunch'],
  },
  {
    key: 'display',
    icon: Monitor,
    group: 'top',
    settingKeys: [
      'general.theme',
      'display.zoomLevel',
      'display.density',
      'display.reduceMotion',
      'display.showDocumentToolbar',
      'display.codeFontFamily',
      'display.codeFontSize',
    ],
  },
  {
    key: 'models',
    icon: Bot,
    group: 'ai',
    settingKeys: [
      'providers.apiKey',
      'providers.baseUrl',
      'providers.modelsPath',
      'providers.authScheme',
      'providers.wireApi',
      'providers.reasoningEffort',
      'providers.hostedWebSearchVersion',
    ],
  },
  { key: 'agents', icon: Terminal, group: 'ai', settingKeys: ['agents.defaultAgent', 'agents.kitEditMode'] },
  { key: 'apps', icon: Cable, group: 'ai', settingKeys: [] },
  { key: 'account', icon: CircleUserRound, group: 'account', settingKeys: [] },
  { key: 'files', icon: Database, group: 'app', settingKeys: [] },
  {
    key: 'notifications',
    icon: Bell,
    group: 'app',
    settingKeys: ['notifications.systemNotifications', 'notifications.sound', 'notifications.showTips'],
  },
  {
    key: 'shortcuts',
    icon: Keyboard,
    group: 'app',
    settingKeys: [
      'shortcuts.commandPalette',
      'shortcuts.newDocument',
      'shortcuts.openWorkspace',
      'shortcuts.closeTab',
      'shortcuts.help',
      'shortcuts.toggleFullscreen',
      'shortcuts.reloadWindow',
    ],
  },
  { key: 'updates', icon: Download, group: 'app', settingKeys: ['general.autoCheckUpdates', 'general.updateBetaChannel'] },
  { key: 'privacy', icon: ShieldCheck, group: 'app', settingKeys: ['general.shareUsageStats'] },
  {
    key: 'network',
    icon: Network,
    group: 'advanced',
    settingKeys: ['proxy.enabled', 'proxy.scheme', 'proxy.host', 'proxy.port', 'proxy.username', 'proxy.password', 'proxy.noProxy'],
  },
  { key: 'kits', icon: Blocks, group: 'advanced', settingKeys: [] },
  { key: 'extensions', icon: Puzzle, group: 'advanced', settingKeys: [] },
  { key: 'developer', icon: Code2, group: 'advanced', settingKeys: ['general.debug'] },
  { key: 'help', icon: LifeBuoy, group: 'help', settingKeys: ['help.checklistOnHome'] },
  { key: 'about', icon: Info, group: 'about', settingKeys: [] },
] as const satisfies ReadonlyArray<{ key: string; icon: unknown; group: string; settingKeys: readonly string[] }>

export type SettingsSectionKey = typeof settingsSections[number]['key']
export type SettingsSectionDefinition = typeof settingsSections[number]
/** A setting's row: its `settingKey`, the target of a search result and of a deep link. */
export type SettingsRowKey = typeof settingsSections[number]['settingKeys'][number]

/** Whether this Kition has `page`: AI apps only where the shell brings the `kition` command, which it says before any module runs. */
export function hasSettingsSection(page: SettingsSectionKey): boolean {
  return page !== 'apps' || (typeof window !== 'undefined' && window.__KITION_DESKTOP__?.oneInstall === true)
}

const shownSections = settingsSections.filter((section) => hasSettingsSection(section.key))

/** Every page outside Advanced, in order (About last). */
export const primarySettingsSections = shownSections.filter((section) => section.group !== 'advanced')
export const advancedSettingsSections = shownSections.filter((section) => section.group === 'advanced')

/** The page a `/settings?section=` names; General for anything else. */
export function resolveSettingsSection(section: unknown): SettingsSectionKey {
  return shownSections.find((item) => item.key === section)?.key ?? 'general'
}

/** The row `row` names when it is a setting of `page` (`/settings?section=&row=`); else none. */
export function resolveSettingsRow(page: SettingsSectionKey, row: unknown): SettingsRowKey | undefined {
  const keys: readonly string[] = settingsSections.find((item) => item.key === page)?.settingKeys ?? []
  return typeof row === 'string' && keys.includes(row) ? row as SettingsRowKey : undefined
}

/** Whether `page` is in the Advanced group of the navigation. */
export function isAdvancedSettingsSection(page: SettingsSectionKey): boolean {
  return advancedSettingsSections.some((section) => section.key === page)
}

// Where each page's searchable copy lives in the i18n resources (the `settings` namespace).
export const settingsSectionContentSources: Record<SettingsSectionKey, Array<{ ns: string; path?: string }>> = {
  general: [{ ns: 'settings', path: 'general' }, { ns: 'settings', path: 'language' }],
  display: [{ ns: 'settings', path: 'display' }],
  models: [{ ns: 'settings', path: 'models' }],
  agents: [{ ns: 'settings', path: 'agents' }],
  apps: [{ ns: 'settings', path: 'apps' }],
  account: [{ ns: 'settings', path: 'account' }],
  files: [{ ns: 'settings', path: 'runtime' }],
  notifications: [{ ns: 'settings', path: 'notificationsPage' }],
  shortcuts: [{ ns: 'settings', path: 'shortcuts' }],
  updates: [{ ns: 'settings', path: 'updatesPage' }],
  privacy: [{ ns: 'settings', path: 'privacy' }],
  network: [{ ns: 'settings', path: 'network' }],
  kits: [{ ns: 'settings', path: 'kits' }],
  extensions: [{ ns: 'settings', path: 'extensions' }],
  developer: [{ ns: 'settings', path: 'developer' }],
  help: [{ ns: 'settings', path: 'help' }],
  about: [{ ns: 'settings', path: 'about' }],
}
