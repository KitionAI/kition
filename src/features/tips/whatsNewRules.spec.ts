import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { SUPPORTED_LOCALES } from '@/i18n'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'
import { compareVersions, createQuietMomentCounter, loadWhatsNew, WHATS_NEW_QUIET_MOMENT, whatsNewDue, whatsNewHighlights, whatsNewUnseen, withWhatsNewSeen } from './whatsNewRules'

const SESSION_START = Date.parse('2026-12-20T09:00:00.000Z')
/** An update confirmed from a version before every version these tests run. */
const UPDATED = { from: '0.1.0' }
/** The versions `.github/workflows/prepare-release.yml` releases. */
const RELEASE_VERSION = /^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$/
const WHATS_NEW_DIR = resolve(__dirname, '../../../public/whats-new')

function returning(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return { ...emptyDesktopState(), firstLaunchAt: '2026-12-10T09:00:00.000Z', lastRunVersion: '0.2.7', ...overrides }
}

describe('when "what\'s new" is due', () => {
  it('shows in the first session after an update', () => {
    expect(whatsNewDue(returning(), '0.2.7', UPDATED, SESSION_START)).toBe(true)
    // The update that brought the version field: the version before it is not known.
    expect(whatsNewDue(returning(), '0.2.7', { from: null }, SESSION_START)).toBe(true)
    // No positive evidence of an update (none, or the state could not be read or stored).
    expect(whatsNewDue(returning(), '0.2.7', null, SESSION_START)).toBe(false)
  })

  it('shows only after an update to a later version: going back from a release without a card to an older one with one shows nothing', () => {
    // 0.2.8 ran (no card, so 0.2.6 is still the one seen); back to 0.2.7.
    const seenOlder = returning({ whatsNewSeenVersion: '0.2.6' })
    expect(whatsNewDue(seenOlder, '0.2.7', { from: '0.2.8' }, SESSION_START)).toBe(false)
    expect(whatsNewDue(seenOlder, '0.2.7', { from: '0.2.7-rc.1' }, SESSION_START)).toBe(true)
    expect(whatsNewDue(returning(), '0.2.7', { from: '0.2.7+build.2' }, SESSION_START)).toBe(false)
    // A development build compares by name alone.
    expect(whatsNewDue(returning(), 'dev', { from: '0.2.7' }, SESSION_START)).toBe(true)
    expect(whatsNewDue(returning(), 'dev', { from: 'dev' }, SESSION_START)).toBe(false)
  })

  it('shows once per version', () => {
    const seen = withWhatsNewSeen(returning(), '0.2.7')
    expect(seen.whatsNewSeenVersion).toBe('0.2.7')
    expect(whatsNewDue(seen, '0.2.7', UPDATED, SESSION_START)).toBe(false)
    expect(whatsNewDue(seen, '0.2.8', UPDATED, SESSION_START)).toBe(true)
  })

  it('shows only for a version later than the one seen last', () => {
    const seen = withWhatsNewSeen(returning(), '0.2.8')
    expect(whatsNewDue(seen, '0.2.7', UPDATED, SESSION_START)).toBe(false)
    expect(whatsNewDue(seen, '0.2.8-rc.1', UPDATED, SESSION_START)).toBe(false)
    expect(whatsNewDue(seen, '0.2.10', UPDATED, SESSION_START)).toBe(true)
    expect(whatsNewUnseen('0.3.0', null)).toBe(true)
    // A seen value that is no version counts as none; a development build shows when it is another.
    expect(whatsNewUnseen('0.3.0', 'unknown')).toBe(true)
    expect(whatsNewUnseen('dev', 'dev')).toBe(false)
    expect(whatsNewUnseen('dev', '0.3.0')).toBe(true)
  })

  it('orders versions as SemVer does, prereleases included', () => {
    const ordered = ['0.2.9', '0.2.10', '0.3.0-alpha', '0.3.0-alpha.1', '0.3.0-alpha.beta', '0.3.0-beta', '0.3.0-beta.2', '0.3.0-beta.11', '0.3.0-rc.1', '0.3.0', '1.0.0']
    for (let index = 1; index < ordered.length; index += 1) {
      expect(compareVersions(ordered[index - 1], ordered[index]), `${ordered[index - 1]} < ${ordered[index]}`).toBe(-1)
      expect(compareVersions(ordered[index], ordered[index - 1]), `${ordered[index]} > ${ordered[index - 1]}`).toBe(1)
    }
    expect(compareVersions('0.3.0+build.5', '0.3.0')).toBe(0)
    expect(compareVersions('0.3', '0.3.0')).toBeNull()
  })

  it('never shows in the person\'s first session', () => {
    expect(whatsNewDue(returning({ firstLaunchAt: null }), '0.2.7', UPDATED, SESSION_START)).toBe(false)
    expect(whatsNewDue(returning({ firstLaunchAt: new Date(SESSION_START + 1).toISOString() }), '0.2.7', UPDATED, SESSION_START)).toBe(false)
  })

  it('asks at the session\'s second quiet moment', () => {
    expect(WHATS_NEW_QUIET_MOMENT).toBe(2)
    const count = createQuietMomentCounter()
    expect([false, true, true, false, false, true, true, false, true].map(count)).toEqual([0, 1, 1, 1, 1, 2, 2, 2, 3])
  })
})

describe('the bundled highlights', () => {
  const file = {
    version: '0.2.7',
    highlights: { 'en-US': ['One', 'Two', 'Three', 'Four'], 'fr-FR': ['Un', '', 7, 'Deux'], 'ru-RU': [] },
  }

  it('reads the person\'s language, at most three, else English', () => {
    expect(whatsNewHighlights(file, '0.2.7', 'en-US')).toEqual(['One', 'Two', 'Three'])
    expect(whatsNewHighlights(file, '0.2.7', 'fr-FR')).toEqual(['Un', 'Deux'])
    expect(whatsNewHighlights(file, '0.2.7', 'ru-RU')).toEqual(['One', 'Two', 'Three'])
    expect(whatsNewHighlights(file, '0.2.7', 'zh-CN')).toEqual(['One', 'Two', 'Three'])
  })

  it('shows nothing for another version, a broken file or a missing one', async () => {
    expect(whatsNewHighlights(file, '0.2.8', 'en-US')).toBeNull()
    expect(whatsNewHighlights({ version: '0.2.7', highlights: {} }, '0.2.7', 'en-US')).toBeNull()
    expect(whatsNewHighlights('nope', '0.2.7', 'en-US')).toBeNull()
    const paths: string[] = []
    const read = async (path: string) => {
      paths.push(path)
      return JSON.stringify(file)
    }
    expect(await loadWhatsNew('0.2.7', 'en-US', read)).toEqual(file)
    expect(paths).toEqual(['whats-new/0.2.7.json'])
    expect(await loadWhatsNew('0.2.7', 'en-US', async () => '<!doctype html>')).toBeNull()
    expect(await loadWhatsNew('0.2.7', 'en-US', async () => {
      throw new Error('404')
    })).toBeNull()
  })

  // Each release that wants a card adds its own file; a release without one shows no card, so no
  // file at all is fine. A file that is there must be complete.
  it('has three highlights in each of the six languages in every bundled file', () => {
    const files = existsSync(WHATS_NEW_DIR) ? readdirSync(WHATS_NEW_DIR).filter((name) => name.endsWith('.json')) : []
    for (const name of files) {
      const version = name.replace(/\.json$/, '')
      expect(version, name).toMatch(RELEASE_VERSION)
      const parsed = JSON.parse(readFileSync(resolve(WHATS_NEW_DIR, name), 'utf8')) as { version: string; highlights: Record<string, string[]> }
      expect(parsed.version, name).toBe(version)
      expect(Object.keys(parsed.highlights).sort(), name).toEqual([...SUPPORTED_LOCALES].sort())
      for (const locale of SUPPORTED_LOCALES) {
        const lines = parsed.highlights[locale]
        expect(lines, `${name} ${locale}`).toHaveLength(3)
        expect(lines.every((line) => typeof line === 'string' && line.trim() !== ''), `${name} ${locale}`).toBe(true)
        expect(whatsNewHighlights(parsed, version, locale)).toEqual(lines)
      }
    }
  })
})
