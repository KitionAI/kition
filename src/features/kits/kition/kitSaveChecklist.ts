import type { ChecklistItem } from '@/services/desktopState'

/**
 * The Getting Started item a successful save of a kit document checks off: "edit and save a
 * document" when the last unsaved edit was the person's. A save never checks off the AI item: an
 * agent's edit is kept or undone only by the person's explicit decision (merging or discarding its
 * draft, Undo this turn), never by a save, which may be the agent's own, the kit's autosave or the
 * person's. A save the agent asked for itself, or one with nothing unsaved, checks off nothing.
 */
export function checklistItemOfSave({ dirty, lastBy, agentSaving }: {
  /** The document had unsaved edits when the save began. */
  dirty: boolean
  /** Who made the last edit. */
  lastBy: 'agent' | 'person'
  /** The agent asked for this save (a run or a batch that saves, or the checkpoint before its write). */
  agentSaving: boolean
}): ChecklistItem | null {
  if (agentSaving || !dirty || lastBy !== 'person') return null
  return 'editAndSave'
}

/** Counts the saves the agent asked for while they run, so a write can tell them from the person's. */
export function agentSaveCounter() {
  let running = 0
  return {
    running: () => running > 0,
    /** Runs `save`, counted as the agent's while it runs when `byAgent` (the default). */
    async run<T>(save: () => Promise<T>, byAgent = true): Promise<T> {
      if (!byAgent) return save()
      running += 1
      try {
        return await save()
      } finally {
        running -= 1
      }
    },
  }
}
