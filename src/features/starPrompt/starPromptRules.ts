/**
 * When Kition asks for a GitHub star, decided on this computer alone from the install-level usage
 * state (`src/services/desktopState.ts`): Kition cannot know whether the person starred, so a
 * "Star on GitHub" answers the prompt for good. Every ask counts the moment the card shows, so a
 * card that is ignored (and the app quit) is put off like one closed with Later: the next ask waits
 * 14 days and twice the use, and after three asks there is none.
 */
import type { DesktopStateCause, DesktopUsageState } from '@/services/desktopState'

const DAY_MS = 24 * 60 * 60 * 1000

export const STAR_PROMPT_RULES = {
  /** Days since the first launch before the first ask. */
  daysSinceFirstLaunch: 7,
  /** Distinct days with activity before the first ask. */
  activeDays: 5,
  /** Saved edits, times the state's `nextThreshold`, that count as real use. */
  savedEdits: 20,
  /** Agent tasks finished without an error, times `nextThreshold`, that count as real use. */
  agentTasks: 3,
  /** Days after an ask before the next one. */
  cooldownDays: 14,
  /** Asks (cards shown) after which Kition never asks again. */
  maxAsks: 3,
} as const

/** The causes of a state change that are a value moment: a save, or an agent task that ended cleanly. */
export function isValueMoment(cause: DesktopStateCause): boolean {
  return cause === 'save' || cause === 'agentTask'
}

/** Whether the prompt is over for good: starred, or asked `maxAsks` times. */
function starPromptClosedForGood(state: DesktopUsageState): boolean {
  return state.starPrompt.completed || state.starPrompt.askedCount >= STAR_PROMPT_RULES.maxAsks
}

/**
 * Whether the usage in `state` earns an ask at `now`: not answered for good, out of its cooldown,
 * 7 days since the first launch with 5 active days, and 20 saved edits or 3 clean agent tasks,
 * each times the threshold factor that every ask doubles.
 */
export function starPromptDue(state: DesktopUsageState, now: Date): boolean {
  if (starPromptClosedForGood(state)) return false
  const { deferredUntil, nextThreshold } = state.starPrompt
  if (deferredUntil !== null) {
    const until = Date.parse(deferredUntil)
    // An unreadable date waits like a cooldown that never ends, rather than asking at once.
    if (Number.isNaN(until) || now.getTime() < until) return false
  }
  const firstLaunch = state.firstLaunchAt === null ? Number.NaN : Date.parse(state.firstLaunchAt)
  if (Number.isNaN(firstLaunch) || now.getTime() - firstLaunch < STAR_PROMPT_RULES.daysSinceFirstLaunch * DAY_MS) return false
  if (state.activeDays < STAR_PROMPT_RULES.activeDays) return false
  return state.savedEdits >= STAR_PROMPT_RULES.savedEdits * nextThreshold
    || state.agentTasksDone >= STAR_PROMPT_RULES.agentTasks * nextThreshold
}

/** The state after "Star on GitHub" (the card, Settings › About or the Help menu): never asked again. */
export function withStarPromptStarred(state: DesktopUsageState): DesktopUsageState {
  return { ...state, starPrompt: { ...state.starPrompt, completed: true } }
}

/**
 * The state after the card showed at `now`: one ask more, 14 days of cooldown, and the thresholds
 * double. Later, × and Escape then only close the card; an ignored card counts the same.
 */
export function withStarPromptAsked(state: DesktopUsageState, now: Date): DesktopUsageState {
  return {
    ...state,
    starPrompt: {
      ...state.starPrompt,
      nextThreshold: state.starPrompt.nextThreshold * 2,
      deferredUntil: new Date(now.getTime() + STAR_PROMPT_RULES.cooldownDays * DAY_MS).toISOString(),
      askedCount: state.starPrompt.askedCount + 1,
    },
  }
}

/** The prompt's fields before and after an ask this window stored (`withStarPromptAsked`). */
export type StarPromptAsk = {
  before: DesktopUsageState['starPrompt']
  after: DesktopUsageState['starPrompt']
}

/**
 * The state after an ask that was stored but whose card never showed (its value moment passed) is
 * given back: the prompt's fields as they were before it, only while they are still that ask's
 * (`null` otherwise: answered, or changed since).
 */
export function withStarPromptAskGivenBack(state: DesktopUsageState, ask: StarPromptAsk): DesktopUsageState | null {
  const current = state.starPrompt
  const { after, before } = ask
  if (current.completed || current.askedCount !== after.askedCount || current.deferredUntil !== after.deferredUntil
    || current.nextThreshold !== after.nextThreshold) return null
  return {
    ...state,
    starPrompt: { ...current, askedCount: before.askedCount, deferredUntil: before.deferredUntil, nextThreshold: before.nextThreshold },
  }
}
