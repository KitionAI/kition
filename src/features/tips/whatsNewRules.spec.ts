import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { SUPPORTED_LOCALES } from '@/i18n'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'
import { createQuietMomentCounter, loadWhatsNew, WHATS_NEW_QUIET_MOMENT, whatsNewDue, whatsNewHighlights, withWhatsNewSeen } from './whatsNewRules'

const SESSION_START = Date.parse('2026-12-20T09:00:00.000Z')
const WHATS_NEW_DIR = resolve(__dirname, '../../../public/whats-new')

function returning(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return { ...emptyDesktopState(), firstLaunchAt: '2026-12-10T09:00:00.000Z', lastRunVersion: '0.2.7', ...overrides }
}

describe('when "what\'s new" is due', () => {
  it('shows in the first session after an update', () => {
    expect(whatsNewDue(returning(), '0.2.7', true, SESSION_START)).toBe(true)
    expect(whatsNewDue(returning(), '0.2.7', false, SESSION_START)).toBe(false)
  })

  it('shows once per version', () => {
    const seen = withWhatsNewSeen(returning(), '0.2.7')
    expect(seen.whatsNewSeenVersion).toBe('0.2.7')
    expect(whatsNewDue(seen, '0.2.7', true, SESSION_START)).toBe(false)
    expect(whatsNewDue(seen, '0.2.8', true, SESSION_START)).toBe(true)
  })

  it('never shows in the person\'s first session', () => {
    expect(whatsNewDue(returning({ firstLaunchAt: null }), '0.2.7', true, SESSION_START)).toBe(false)
    expect(whatsNewDue(returning({ firstLaunchAt: new Date(SESSION_START + 1).toISOString() }), '0.2.7', true, SESSION_START)).toBe(false)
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
    expect(await loadWhatsNew('0.2.7', 'en-US', read)).toEqual(['One', 'Two', 'Three'])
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
      expect(version, name).toMatch(/^\d+\.\d+\.\d+$/)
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
