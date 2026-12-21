import { describe, expect, it } from 'vitest'
import { emptyDesktopState, type DesktopUsageState } from '@/services/desktopState'
import { isOfficeFile, TIP_RULES, tipDue, TIPS, withTipGivenBack, withTipSeen, type TipContext } from './tipRules'

const SESSION_START = Date.parse('2026-12-20T09:00:00.000Z')
const SESSION = { id: `${SESSION_START}-1`, startedAt: SESSION_START }
const ON: TipContext = { showTips: true, session: SESSION }

/** A person who first ran Kition before this session, with `overrides`. */
function returning(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return { ...emptyDesktopState(), firstLaunchAt: '2026-12-10T09:00:00.000Z', activeDays: 3, ...overrides }
}

describe('when a tip is due', () => {
  it('shows the tip that follows each moment', () => {
    expect(TIP_RULES).toEqual({ maxTips: 4 })
    expect(tipDue('editorOpened', returning(), ON)?.id).toBe('editorCommands')
    expect(tipDue('aiEditDone', returning(), ON)?.id).toBe('aiHistory')
    expect(tipDue('officeFileSaved', returning(), ON)?.id).toBe('officeVersions')
    expect(TIPS.length).toBeLessThanOrEqual(TIP_RULES.maxTips)
  })

  it('shows each tip once', () => {
    const seen = withTipSeen(returning(), 'editorCommands', 'an-earlier-run')
    expect(seen.tips).toEqual({ seen: ['editorCommands'], shownInSessions: ['an-earlier-run'] })
    expect(withTipSeen(seen, 'editorCommands', 'an-earlier-run').tips.seen).toEqual(['editorCommands'])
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

  it('shows at most one tip per session (one run of the app)', () => {
    const shown = withTipSeen(returning(), 'editorCommands', SESSION.id)
    expect(tipDue('aiEditDone', shown, ON)).toBeNull()
    expect(tipDue('aiEditDone', shown, { ...ON, session: { id: 'the-next-run', startedAt: SESSION_START + 3_600_000 } })?.id).toBe('aiHistory')
  })

  it('keeps every session that showed one: a window of an older run still open shows no second tip', () => {
    const older = withTipSeen(returning(), 'editorCommands', SESSION.id)
    const next = { id: 'the-next-run', startedAt: SESSION_START + 3_600_000 }
    const both = withTipSeen(older, 'aiHistory', next.id)
    expect(both.tips.shownInSessions).toEqual([SESSION.id, next.id])
    expect(tipDue('officeFileSaved', both, ON)).toBeNull()
    expect(tipDue('officeFileSaved', both, { ...ON, session: next })).toBeNull()
  })

  it('keeps the latest sessions only', () => {
    let state = returning()
    for (let run = 0; run < 40; run += 1) state = withTipSeen(state, 'editorCommands', `run-${run}`)
    expect(state.tips.shownInSessions).toHaveLength(16)
    expect(state.tips.shownInSessions?.at(-1)).toBe('run-39')
    expect(state.tips.shownInSessions?.[0]).toBe('run-24')
  })

  it('gives back a tip stored as shown that never showed', () => {
    const shown = withTipSeen(returning({ tips: { seen: ['officeVersions'], shownInSessions: ['an-earlier-run'] } }), 'editorCommands', SESSION.id)
    const back = withTipGivenBack(shown, 'editorCommands', SESSION.id)
    expect(back?.tips).toEqual({ seen: ['officeVersions'], shownInSessions: ['an-earlier-run'] })
    expect(tipDue('editorOpened', back!, ON)?.id).toBe('editorCommands')
    expect(withTipGivenBack(back!, 'editorCommands', SESSION.id)).toBeNull()
    expect(withTipGivenBack(withTipSeen(returning(), 'editorCommands', SESSION.id), 'editorCommands', SESSION.id)?.tips).toEqual({ seen: [] })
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
