/**
 * The app's top-level location as a value: which full-screen view the URL
 * names and what that view needs. The shell parses the URL once, applies
 * the result, and never reads `window.location` piecemeal.
 */
import type { SettingsSectionKey } from '@/features/settings/DesktopSettingsPage'

export type AppLocation =
  | { view: 'documents' }
  | { view: 'settings'; section: SettingsSectionKey }

export type AppView = AppLocation['view']

const DEFAULT_APP_PATHNAME = '/documents'

const settingsSectionKeys: SettingsSectionKey[] = [
  'general',
  'account',
  'models',
  'display',
  'network',
  'extensions',
  'runtime',
  'developer',
  'about',
]

export function resolveSettingsSection(section: unknown): SettingsSectionKey {
  if (typeof section !== 'string') return 'general'
  return settingsSectionKeys.includes(section as SettingsSectionKey)
    ? section as SettingsSectionKey
    : 'general'
}

/** Pathnames the shell still serves; anything else returns to the documents workspace. */
export function normalizeAppPathname(pathname: string): string {
  if (pathname === '/') return DEFAULT_APP_PATHNAME
  if (
    pathname === DEFAULT_APP_PATHNAME
    || pathname === '/settings'
  ) {
    return pathname
  }
  return DEFAULT_APP_PATHNAME
}

export function parseAppLocation(input: { pathname: string; search: string; state: unknown }): AppLocation {
  const pathname = normalizeAppPathname(input.pathname)
  if (pathname === '/settings') {
    return { view: 'settings', section: resolveSettingsSection(new URLSearchParams(input.search).get('section')) }
  }
  return { view: 'documents' }
}

/** The pathname a location lives at. */
export function appLocationPathname(location: AppLocation): string {
  switch (location.view) {
    case 'settings':
      return '/settings'
    default:
      return DEFAULT_APP_PATHNAME
  }
}

/** The location the browser is showing right now. */
export function readAppLocation(): AppLocation {
  return parseAppLocation({
    pathname: window.location.pathname,
    search: window.location.search,
    state: window.history.state,
  })
}

/** Returns the URL to the documents workspace when it currently names `view`. Closing a view must not disturb an unrelated URL. */
export function leaveAppView(view: AppView) {
  if (readAppLocation().view !== view) return
  window.history.replaceState(window.history.state, '', DEFAULT_APP_PATHNAME)
}
