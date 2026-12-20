import { describe, expect, it } from 'vitest'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'
import { isOfficeFile, TIP_RULES, tipDue, TIPS, withTipSeen, type TipContext } from './tipRules'

const SESSION_START = Date.parse('2026-12-20T09:00:00.000Z')
const ON: TipContext = { showTips: true, shownThisSession: 0, sessionStart: SESSION_START }

/** A person who first ran Kition before this session, with `overrides`. */
function returning(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return { ...emptyDesktopState(), firstLaunchAt: '2026-12-10T09:00:00.000Z', activeDays: 3, ...overrides }
}

describe('when a tip is due', () => {
  it('shows the tip that follows each moment', () => {
    expect(TIP_RULES).toEqual({ maxTips: 4, perSession: 1 })
    expect(tipDue('editorOpened', returning(), ON)?.id).toBe('editorCommands')
    expect(tipDue('aiEditDone', returning(), ON)?.id).toBe('aiHistory')
    expect(tipDue('officeFileSaved', returning(), ON)?.id).toBe('officeVersions')
    expect(TIPS.length).toBeLessThanOrEqual(TIP_RULES.maxTips)
  })

  it('shows each tip once', () => {
    const seen = withTipSeen(returning(), 'editorCommands')
    expect(seen.tips.seen).toEqual(['editorCommands'])
    expect(withTipSeen(seen, 'editorCommands').tips.seen).toEqual(['editorCommands'])
    expect(tipDue('editorOpened', seen, ON)).toBeNull()
    expect(tipDue('aiEditDone', seen, ON)?.id).toBe('aiHistory')
  })

  it('skips a tip about a feature the person already used', () => {
    const palette = returning({ tips: { seen: [], featuresUsed: ['commandPalette'] } })
    expect(tipDue('editorOpened', palette, ON)).toBeNull()
    expect(tipDue('aiEditDone', palette, ON)?.id).toBe('aiHistory')
    const history = returning({ tips: { seen: [], featuresUsed: ['history'] } })
    expect(tipDue('aiEditDone', history, ON)).toBeNull()
    expect(tipDue('officeFileSaved', history, ON)).toBeNull()
    expect(tipDue('editorOpened', history, ON)?.id).toBe('editorCommands')
  })

  it('shows at most one tip per session', () => {
    expect(tipDue('aiEditDone', returning(), { ...ON, shownThisSession: 1 })).toBeNull()
  })

  it('shows at most four tips ever', () => {
    const four = returning({ tips: { seen: ['a', 'b', 'c', 'd'] } })
    expect(tipDue('editorOpened', four, ON)).toBeNull()
    expect(tipDue('editorOpened', returning({ tips: { seen: ['a', 'b', 'c'] } }), ON)?.id).toBe('editorCommands')
  })

  it('shows none in the first session', () => {
    expect(tipDue('editorOpened', emptyDesktopState(), ON)).toBeNull()
    expect(tipDue('editorOpened', returning({ firstLaunchAt: new Date(SESSION_START).toISOString() }), ON)).toBeNull()
    expect(tipDue('editorOpened', returning({ firstLaunchAt: new Date(SESSION_START + 60_000).toISOString() }), ON)).toBeNull()
    expect(tipDue('editorOpened', returning({ firstLaunchAt: 'yesterday' }), ON)).toBeNull()
    expect(tipDue('editorOpened', returning({ firstLaunchAt: new Date(SESSION_START - 1).toISOString() }), ON)?.id).toBe('editorCommands')
  })

  it('shows none when Show tips is off', () => {
    expect(tipDue('editorOpened', returning(), { ...ON, showTips: false })).toBeNull()
  })
})

describe('office files', () => {
  it('are the office formats Kition knows, by extension', () => {
    expect(['report.docx', 'Q4/budget.XLSX', 'deck.pptx', 'old.xls', 'old.ppt'].map(isOfficeFile)).toEqual([true, true, true, true, true])
    expect(['notes.md', 'paper.pdf', 'data.csv', 'photo.png', 'docx', 'readme'].map(isOfficeFile)).toEqual([false, false, false, false, false, false])
  })
})
