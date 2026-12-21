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
  /** This write is the agent's save (a run or a batch that saves, or the checkpoint before its write). */
  agentSaving: boolean
}): ChecklistItem | null {
  if (agentSaving || !dirty || lastBy !== 'person') return null
  return 'editAndSave'
}

/**
 * The saves the agent asked for, so that each write of the document can be told the agent's or the
 * person's. Each such save owns one write: the first write of the document after it began that no
 * earlier agent save took. Any other write is the person's, also one made while the agent's save
 * runs (their own save meanwhile), so only what the agent saved counts as the agent's.
 */
export function agentSaveWrites() {
  const running: Array<{ wrote: boolean }> = []
  return {
    /** A write of the document begins: whether it is an agent's save (it takes that save's one write). */
    claimWrite(): boolean {
      const save = running.find((each) => !each.wrote)
      if (!save) return false
      save.wrote = true
      return true
    },
    /** Runs `save`, whose write is the agent's, when `byAgent` (the default). */
    async run<T>(save: () => Promise<T>, byAgent = true): Promise<T> {
      if (!byAgent) return save()
      const own = { wrote: false }
      running.push(own)
      try {
        return await save()
      } finally {
        running.splice(running.indexOf(own), 1)
      }
    },
  }
}
