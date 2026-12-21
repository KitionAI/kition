/**
 * The moments a proactive surface may follow (a tip after an editor opened, an office file saved
 * with a checkpoint, or an agent turn whose changes Version history keeps), told by the place they happen. The places
 * only tell; what follows a moment is the surface's own rule (`src/features/tips/`), so they never
 * load a surface.
 */
export type ProactiveMoment =
  /** An editor (any kit's frame) became the active one. */
  | { type: 'editorOpened' }
  /**
   * The person saved the workspace document at `path`, and its version history recorded the save
   * as a checkpoint of that document (not a file saved outside the workspace, nor in the browser
   * preview, which keeps no history).
   */
  | { type: 'documentCheckpointSaved'; path: string }
  /**
   * An agent turn ended: `clean` without an error or a stop; `keptVersions` when it ended cleanly,
   * changed at least one document, and Version history keeps, for every document it changed, the
   * version before the turn and the one the turn saved, with nothing since.
   */
  | { type: 'agentTurnEnded'; clean: boolean; keptVersions: boolean }

type Listener = (moment: ProactiveMoment) => void

const listeners = new Set<Listener>()

/** Tells the proactive surfaces that `moment` happened now. */
export function noteProactiveMoment(moment: ProactiveMoment): void {
  listeners.forEach((listener) => listener(moment))
}

/** Calls `listener` at each moment; answers the function that stops it. */
export function subscribeProactiveMoments(listener: Listener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
