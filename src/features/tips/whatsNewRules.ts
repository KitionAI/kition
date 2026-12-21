/**
 * When Kition shows "what's new", decided on this computer alone: in the first session (one run of
 * the app, `appSession`) after an update to a later version, never in the person's first session, once per version
 * and only for a version later than the one seen last, at the window's second quiet moment. The
 * highlights are bundled with the app: each release that wants a card adds
 * `public/whats-new/<version>.json` (its version, and exactly three short highlights in each of the
 * six languages; `whatsNewRules.spec.ts` checks every file). A release without a file shows no card.
 */
import { readBundledAssetText } from '@/lib/bundledAssets'
import { inFirstSession, type DesktopUsageState } from '@/services/desktopState'

/** The quiet moment of the session at which "what's new" asks to show (the first is the person's own). */
export const WHATS_NEW_QUIET_MOMENT = 2

/** The highlights shown at most. */
const MAX_HIGHLIGHTS = 3

/** The locale whose highlights stand in for a locale the file lacks. */
const FALLBACK_LOCALE = 'en-US'

/** A version as `prepare-release.yml` allows it: `major.minor.patch`, then a prerelease (`-rc.1`) or build (`+…`). */
const VERSION = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/

/**
 * The SemVer order of two versions: negative when `a` comes before `b`, positive after, 0 when
 * they are the same release (build metadata does not count); `null` when either is not a version.
 */
export function compareVersions(a: string, b: string): number | null {
  const left = VERSION.exec(a)
  const right = VERSION.exec(b)
  if (!left || !right) return null
  for (let index = 1; index <= 3; index += 1) {
    const difference = Number(left[index]) - Number(right[index])
    if (difference) return Math.sign(difference)
  }
  // A release comes after its prereleases.
  if (!left[4] || !right[4]) return left[4] ? -1 : right[4] ? 1 : 0
  const ours = left[4].split('.')
  const theirs = right[4].split('.')
  for (let index = 0; index < Math.max(ours.length, theirs.length); index += 1) {
    if (ours[index] === undefined) return -1
    if (theirs[index] === undefined) return 1
    if (ours[index] === theirs[index]) continue
    const [x, y] = [ours[index], theirs[index]]
    const numeric = [/^\d+$/.test(x), /^\d+$/.test(y)]
    // Numeric identifiers compare as numbers and come before alphanumeric ones.
    if (numeric[0] && numeric[1]) return Math.sign(Number(x) - Number(y))
    if (numeric[0] !== numeric[1]) return numeric[0] ? -1 : 1
    return x < y ? -1 : 1
  }
  return 0
}

/**
 * Whether "what's new" of `version` is still to show after the one seen last (`seen`): only a
 * later version than the one seen shows, so going back to an older version shows nothing. A seen
 * value that is no version counts as none; a running version that is no version (a development
 * build) shows only if it is not the one seen.
 */
export function whatsNewUnseen(version: string, seen: string | null): boolean {
  if (seen === null) return true
  const order = compareVersions(version, seen)
  if (order !== null) return order > 0
  return VERSION.test(version) ? true : version !== seen
}

/**
 * Whether "what's new" of `version` is due: this session is the first after an update to it
 * (`update`, from `confirmedUpdate`: `null` without positive evidence of one, a failure to read or
 * store the state included), an update to a later version than the one that ran before (going back
 * to an older version shows nothing, whatever was seen), not the person's first session, and
 * `version` is later than the version whose card was seen last.
 */
export function whatsNewDue(state: DesktopUsageState, version: string, update: { from: string | null } | null, sessionStart: number): boolean {
  if (!update || inFirstSession(state, sessionStart)) return false
  // A version that ran before and is not earlier: no upgrade (a development build compares by name alone).
  if (update.from !== null && (compareVersions(version, update.from) ?? (version === update.from ? 0 : 1)) <= 0) return false
  return whatsNewUnseen(version, state.whatsNewSeenVersion)
}

/** The state after the card of `version` was shown: it never shows again for that version or an older one. */
export function withWhatsNewSeen(state: DesktopUsageState, version: string): DesktopUsageState {
  return { ...state, whatsNewSeenVersion: version }
}

/**
 * The state after the card of `version`, stored as seen over `previous`, never showed: `previous`
 * is the one seen again. `null` (nothing to store) when another version is stored as seen since.
 */
export function withWhatsNewGivenBack(state: DesktopUsageState, version: string, previous: string | null): DesktopUsageState | null {
  return state.whatsNewSeenVersion === version ? { ...state, whatsNewSeenVersion: previous } : null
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

/**
 * The bundled "what's new" file of `version`, when it has highlights for `locale` (or English);
 * `null` when the app has none for it. The card picks the lines of the language shown when it
 * renders (`whatsNewHighlights`).
 */
export async function loadWhatsNew(version: string, locale: string, read: (path: string) => Promise<string> = readBundledAssetText): Promise<unknown> {
  try {
    const file: unknown = JSON.parse(await read(`whats-new/${version}.json`))
    return whatsNewHighlights(file, version, locale) ? file : null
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
