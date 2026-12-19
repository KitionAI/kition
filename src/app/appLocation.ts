/**
 * The app's top-level location as a value: which full-screen view the URL
 * names and what that view needs. The shell parses the URL once, applies
 * the result, and never reads `window.location` piecemeal.
 */
import {
  resolveSettingsRow,
  resolveSettingsSection,
  type SettingsRowKey,
  type SettingsSectionKey,
} from '@/features/settings/sections/sectionRegistry'

export { resolveSettingsSection }

export type AppLocation =
  | { view: 'documents' }
  | { view: 'settings'; section: SettingsSectionKey; row?: SettingsRowKey; intent?: string }

export type AppView = AppLocation['view']

const DEFAULT_APP_PATHNAME = '/documents'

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
    // `/settings?section=<page>&row=<settingKey>&intent=<…>`: a row not on that page is ignored.
    const params = new URLSearchParams(input.search)
    const section = resolveSettingsSection(params.get('section'))
    const row = resolveSettingsRow(section, params.get('row'))
    const intent = params.get('intent') || undefined
    return { view: 'settings', section, ...(row ? { row } : {}), ...(intent ? { intent } : {}) }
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
