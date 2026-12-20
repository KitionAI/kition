/**
 * When Kition shows a tip, decided on this computer alone from the install-level usage state
 * (`src/services/desktopState.ts`): each tip once, at most four ever and one per session, none in
 * the person's first session, and none about a feature the person already used.
 */
import { inFirstSession, type DesktopUsageState } from '@/services/desktopState'
import { inferWorkspaceItemFormat } from '@/services/workspaceFormats'

/** What happened that a tip may follow. */
export type TipMoment = 'editorOpened' | 'aiEditDone' | 'officeFileSaved'

/** A feature a tip is about; once used, its tips are skipped (`recordFeatureUsed`). */
type TipFeature = 'commandPalette' | 'history'

export type Tip = {
  /** Stored in `tips.seen` once shown, and the key of its strings (`workspace:tips.<id>`). */
  id: string
  moment: TipMoment
  feature: TipFeature
}

/** Every tip, by the moment it follows. */
export const TIPS: readonly Tip[] = [
  { id: 'editorCommands', moment: 'editorOpened', feature: 'commandPalette' },
  { id: 'aiHistory', moment: 'aiEditDone', feature: 'history' },
  { id: 'officeVersions', moment: 'officeFileSaved', feature: 'history' },
]

export const TIP_RULES = {
  /** Tips shown on this computer, ever. */
  maxTips: 4,
  /** Tips shown in one session. */
  perSession: 1,
} as const

/** What a tip depends on besides the stored state. */
export type TipContext = {
  /** Settings › Notifications › Show tips. */
  showTips: boolean
  /** Tips shown in this session (this load of the window's page). */
  shownThisSession: number
  /** When this session began (the page's load); the state's first launch at or after it is the first session. */
  sessionStart?: number
}

/**
 * The tip that follows `moment` now, if one is due: tips on, not the first session, fewer than
 * one tip this session and four ever, the tip not shown before, and its feature not used yet.
 */
export function tipDue(moment: TipMoment, state: DesktopUsageState, context: TipContext): Tip | null {
  if (!context.showTips || context.shownThisSession >= TIP_RULES.perSession) return null
  if (state.tips.seen.length >= TIP_RULES.maxTips || inFirstSession(state, context.sessionStart)) return null
  const used = state.tips.featuresUsed ?? []
  return TIPS.find((tip) => tip.moment === moment && !state.tips.seen.includes(tip.id) && !used.includes(tip.feature)) ?? null
}

/** The state after `tipId` was shown: it never shows again. */
export function withTipSeen(state: DesktopUsageState, tipId: string): DesktopUsageState {
  return state.tips.seen.includes(tipId) ? state : { ...state, tips: { ...state.tips, seen: [...state.tips.seen, tipId] } }
}

/** The formats Kition knows itself that are office documents. */
const OFFICE_FORMATS: ReadonlySet<string> = new Set(['docx', 'xlsx', 'pptx'])

/** Whether the file at `path` is an office document (`.docx`, `.xlsx`, `.pptx`, `.xls`, `.ppt`), by its extension. */
export function isOfficeFile(path: string): boolean {
  return OFFICE_FORMATS.has(inferWorkspaceItemFormat(path))
}
