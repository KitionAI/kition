import { describe, expect, it } from 'vitest'
import { emptyDesktopState, type DesktopStateCause, type DesktopUsageState } from '@/services/desktopState'
import {
  isValueMoment,
  starPromptDue,
  STAR_PROMPT_RULES,
  withStarPromptAskGivenBack,
  withStarPromptAsked,
  withStarPromptStarred,
} from './starPromptRules'

const NOW = new Date('2026-12-20T10:00:00.000Z')
const DAY = 24 * 60 * 60 * 1000

/** Eight days of real use: past the 7 days and 5 active days, with `overrides`. */
function used(overrides: Partial<DesktopUsageState> = {}): DesktopUsageState {
  return {
    ...emptyDesktopState(),
    firstLaunchAt: new Date(NOW.getTime() - 8 * DAY).toISOString(),
    activeDays: 5,
    lastActiveDay: '2026-12-20',
    savedEdits: 20,
    agentTasksDone: 0,
    ...overrides,
  }
}

describe('when the star prompt is due', () => {
  it('asks after 7 days, 5 active days and 20 saved edits', () => {
    expect(STAR_PROMPT_RULES).toEqual({ daysSinceFirstLaunch: 7, activeDays: 5, savedEdits: 20, agentTasks: 3, cooldownDays: 14, maxAsks: 3 })
    expect(starPromptDue(used(), NOW)).toBe(true)
  })

  it('asks after 3 clean agent tasks instead of the saves', () => {
    expect(starPromptDue(used({ savedEdits: 0, agentTasksDone: 3 }), NOW)).toBe(true)
    expect(starPromptDue(used({ savedEdits: 19, agentTasksDone: 2 }), NOW)).toBe(false)
  })

  it('waits for 7 days since the first launch', () => {
    const sevenDays = new Date(NOW.getTime() - 7 * DAY).toISOString()
    expect(starPromptDue(used({ firstLaunchAt: sevenDays }), NOW)).toBe(true)
    expect(starPromptDue(used({ firstLaunchAt: new Date(NOW.getTime() - 7 * DAY + 60_000).toISOString() }), NOW)).toBe(false)
    expect(starPromptDue(used({ firstLaunchAt: null }), NOW)).toBe(false)
    expect(starPromptDue(used({ firstLaunchAt: 'yesterday' }), NOW)).toBe(false)
  })

  it('waits for 5 active days', () => {
    expect(starPromptDue(used({ activeDays: 4 }), NOW)).toBe(false)
  })

  it('never asks once starred, or after three asks', () => {
    expect(starPromptDue(withStarPromptStarred(used({ savedEdits: 500 })), NOW)).toBe(false)
    const asked = used({ savedEdits: 10_000, starPrompt: { completed: false, nextThreshold: 8, deferredUntil: null, askedCount: 3 } })
    expect(starPromptDue(asked, NOW)).toBe(false)
    expect(starPromptDue({ ...asked, starPrompt: { ...asked.starPrompt, askedCount: 2 } }, NOW)).toBe(true)
  })

  it('counts only saves and clean agent tasks as value moments, never another window’s change read again', () => {
    const causes: DesktopStateCause[] = ['activity', 'save', 'agentTask', 'update', 'refresh']
    expect(causes.filter(isValueMoment)).toEqual(['save', 'agentTask'])
  })
})

describe('each ask (the card shown)', () => {
  it('doubles the thresholds, waits 14 days and counts one ask', () => {
    const once = withStarPromptAsked(used(), NOW)
    expect(once.starPrompt).toEqual({
      completed: false,
      nextThreshold: 2,
      deferredUntil: new Date(NOW.getTime() + 14 * DAY).toISOString(),
      askedCount: 1,
    })
    // In the cooldown nothing asks, whatever the use.
    const during = new Date(NOW.getTime() + 14 * DAY - 60_000)
    expect(starPromptDue({ ...once, savedEdits: 1_000 }, during)).toBe(false)
    // After it, the use must reach the doubled thresholds: 40 saves or 6 clean agent tasks.
    const after = new Date(NOW.getTime() + 14 * DAY)
    expect(starPromptDue({ ...once, savedEdits: 39, agentTasksDone: 5 }, after)).toBe(false)
    expect(starPromptDue({ ...once, savedEdits: 40 }, after)).toBe(true)
    expect(starPromptDue({ ...once, savedEdits: 0, agentTasksDone: 6 }, after)).toBe(true)
  })

  it('stops asking after the third ask', () => {
    let state = used({ savedEdits: 1_000_000, agentTasksDone: 1_000_000 })
    let now = NOW
    for (let ask = 1; ask <= 3; ask += 1) {
      expect(starPromptDue(state, now)).toBe(true)
      state = withStarPromptAsked(state, now)
      now = new Date(now.getTime() + 15 * DAY)
    }
    expect(state.starPrompt).toMatchObject({ askedCount: 3, nextThreshold: 8, completed: false })
    expect(starPromptDue(state, new Date(now.getTime() + 365 * DAY))).toBe(false)
  })

  it('waits for good on a cooldown date it cannot read', () => {
    const broken = used({ starPrompt: { completed: false, nextThreshold: 1, deferredUntil: 'soon', askedCount: 1 } })
    expect(starPromptDue(broken, NOW)).toBe(false)
  })
})

describe('an ask whose card never showed', () => {
  it('is given back while the prompt is still that ask’s, and only then', () => {
    const before = used({ savedEdits: 30 })
    const asked = withStarPromptAsked(before, NOW)
    const ask = { before: before.starPrompt, after: asked.starPrompt }
    // Another window saved meanwhile: its count stays.
    expect(withStarPromptAskGivenBack({ ...asked, savedEdits: 31 }, ask)).toEqual({ ...before, savedEdits: 31 })
    expect(withStarPromptAskGivenBack(withStarPromptStarred(asked), ask)).toBeNull()
    expect(withStarPromptAskGivenBack(before, ask)).toBeNull()
    expect(withStarPromptAskGivenBack(withStarPromptAsked(asked, new Date(NOW.getTime() + 15 * DAY)), ask)).toBeNull()
  })
})
