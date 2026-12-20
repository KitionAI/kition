import { isOfficeFile, type TipMoment } from './tipRules'

type Listener = (moment: TipMoment) => void

const listeners = new Set<Listener>()

/** Tells the tips that `moment` happened now (an editor opened, an AI edit, an office file saved). */
export function noteTipMoment(moment: TipMoment): void {
  listeners.forEach((listener) => listener(moment))
}

/** A document was saved at `path`: an office file's save is a tip's moment. */
export function noteDocumentSaved(path: string): void {
  if (isOfficeFile(path)) noteTipMoment('officeFileSaved')
}

/** Calls `listener` at each moment; answers the function that stops it. */
export function subscribeTipMoments(listener: Listener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
