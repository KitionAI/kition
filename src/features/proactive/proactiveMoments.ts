/**
 * The moments a proactive surface may follow (a tip after an editor opened, an office file saved
 * or an agent's edit), told by the place they happen. The places only tell; what follows a moment
 * is the surface's own rule (`src/features/tips/`), so they never load a surface.
 */
export type ProactiveMoment =
  /** An editor (any kit's frame) became the active one. */
  | { type: 'editorOpened' }
  /** A document was saved at `path`. */
  | { type: 'documentSaved'; path: string }
  /** An agent changed an open document (a kit reported a change by the agent). */
  | { type: 'agentDocumentEdit' }
  /** An agent turn ended: `clean` without an error or a stop; `editedDocuments` when its tools wrote a document. */
  | { type: 'agentTurnEnded'; clean: boolean; editedDocuments: boolean }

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
