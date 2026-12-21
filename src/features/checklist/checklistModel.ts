import { CHECKLIST_ITEMS, type ChecklistItem, type DesktopUsageState } from '@/services/desktopState'

type ChecklistEntry = {
  id: ChecklistItem
  /** When the person did it (ISO 8601); absent while it is still to do. */
  doneAt?: string
}

export type ChecklistProgress = {
  /** Every item, in the checklist's order. */
  items: ChecklistEntry[]
  /** The items still to do, in order. */
  remaining: ChecklistEntry[]
  done: number
  total: number
  /** The person hid the checklist from the workspace's home. */
  hidden: boolean
}

/** The checklist as the usage state has it. */
export function checklistProgress(state: DesktopUsageState): ChecklistProgress {
  const items = CHECKLIST_ITEMS.map((id): ChecklistEntry => {
    const doneAt = state.onboarding.checklist[id]
    return doneAt ? { id, doneAt } : { id }
  })
  const remaining = items.filter((item) => !item.doneAt)
  return {
    items,
    remaining,
    done: items.length - remaining.length,
    total: items.length,
    hidden: Boolean(state.onboarding.checklistHiddenAt),
  }
}

/** Whether the workspace's home shows the checklist: something is left to do and it is not hidden. */
export function showsChecklistOnHome(progress: ChecklistProgress | null): progress is ChecklistProgress {
  return Boolean(progress && !progress.hidden && progress.remaining.length > 0)
}
