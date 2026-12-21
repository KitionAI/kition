/**
 * When Kition shows "what's new", decided on this computer alone: in the first session (one run of
 * the app, `appSession`) after an update, never in the person's first session, once per version,
 * at the window's second quiet moment. The highlights are bundled with the app: each release that
 * wants a card adds `public/whats-new/<version>.json` (its version, and exactly three short
 * highlights in each of the six languages; `whatsNewRules.spec.ts` checks every file). A release
 * without a file shows no card.
 */
import { readBundledAssetText } from '@/lib/bundledAssets'
import { inFirstSession, type DesktopUsageState } from '@/services/desktopState'

/** The quiet moment of the session at which "what's new" asks to show (the first is the person's own). */
export const WHATS_NEW_QUIET_MOMENT = 2

/** The highlights shown at most. */
const MAX_HIGHLIGHTS = 3

/** The locale whose highlights stand in for a locale the file lacks. */
const FALLBACK_LOCALE = 'en-US'

/**
 * Whether "what's new" of `version` is due: this session is the first after an update
 * (`firstSessionAfterUpdate`), not the person's first session, and the version's card was not
 * shown before.
 */
export function whatsNewDue(state: DesktopUsageState, version: string, afterUpdate: boolean, sessionStart: number): boolean {
  return afterUpdate && state.whatsNewSeenVersion !== version && !inFirstSession(state, sessionStart)
}

/** The state after the card of `version` was shown: it never shows again for that version. */
export function withWhatsNewSeen(state: DesktopUsageState, version: string): DesktopUsageState {
  return { ...state, whatsNewSeenVersion: version }
}

/**
 * The highlights of a bundled "what's new" file for `version` in `locale` (or English when the
 * file lacks the locale), at most three; `null` when the file is not the version's or has none.
 */
export function whatsNewHighlights(file: unknown, version: string, locale: string): string[] | null {
  if (!file || typeof file !== 'object') return null
  const { version: fileVersion, highlights } = file as { version?: unknown; highlights?: unknown }
  if (fileVersion !== version || !highlights || typeof highlights !== 'object') return null
  const byLocale = highlights as Record<string, unknown>
  const pick = (value: unknown) => (Array.isArray(value) ? value.filter((line): line is string => typeof line === 'string' && line.trim() !== '') : [])
  const lines = pick(byLocale[locale]).length ? pick(byLocale[locale]) : pick(byLocale[FALLBACK_LOCALE])
  return lines.length ? lines.slice(0, MAX_HIGHLIGHTS) : null
}

/** The bundled highlights of `version` in `locale`; `null` when the app has none for it. */
export async function loadWhatsNew(version: string, locale: string, read: (path: string) => Promise<string> = readBundledAssetText): Promise<string[] | null> {
  try {
    return whatsNewHighlights(JSON.parse(await read(`whats-new/${version}.json`)), version, locale)
  } catch {
    return null
  }
}

/**
 * Counts the session's quiet moments from samples of `isQuietMoment`: each change from busy (or
 * the session's start) to quiet is one.
 */
export function createQuietMomentCounter() {
  let quiet = false
  let count = 0
  return (quietNow: boolean) => {
    if (quietNow && !quiet) count += 1
    quiet = quietNow
    return count
  }
}
