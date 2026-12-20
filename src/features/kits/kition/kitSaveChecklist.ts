import type { ChecklistItem } from '@/services/desktopState'

/**
 * The Getting Started item a successful save of a kit document checks off: the person's own edit
 * saved is "edit and save a document"; the agent's edit the person saved is the agent's change
 * kept. A save the agent asked for itself, or one with nothing unsaved, checks off nothing.
 */
export function checklistItemOfSave({ dirty, lastBy, agentSaving }: {
  /** The document had unsaved edits when the save began. */
  dirty: boolean
  /** Who made the last edit. */
  lastBy: 'agent' | 'person'
  /** The agent asked for this save (a run that saves, or the checkpoint before its write). */
  agentSaving: boolean
}): ChecklistItem | null {
  if (agentSaving || !dirty) return null
  return lastBy === 'agent' ? 'agentChange' : 'editAndSave'
}

/** Counts the saves the agent asked for while they run, so a write can tell them from the person's. */
export function agentSaveCounter() {
  let running = 0
  return {
    running: () => running > 0,
    async run<T>(save: () => Promise<T>): Promise<T> {
      running += 1
      try {
        return await save()
      } finally {
        running -= 1
      }
    },
  }
}
