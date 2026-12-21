import type { ProactiveMoment } from '@/features/proactive/public'
import { isOfficeFile, type TipMoment } from './tipRules'

/**
 * The tip moment a proactive moment is, if any: an editor opened; an office file's save that its
 * version history recorded (so the document keeps versions to go back to); the clean end of an
 * agent turn whose changes Version history keeps (the agent feature reads that from the turn's own
 * tool runs and the documents' checkpoints, so nothing is carried from one session or turn to
 * another).
 */
export function tipMomentOf(moment: ProactiveMoment): TipMoment | null {
  switch (moment.type) {
    case 'editorOpened':
      return 'editorOpened'
    case 'documentCheckpointSaved':
      return isOfficeFile(moment.path) ? 'officeFileSaved' : null
    case 'agentTurnEnded':
      return moment.clean && moment.keptVersions ? 'aiEditDone' : null
  }
}
