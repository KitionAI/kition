import type { ProactiveMoment } from '@/features/proactive/public'
import { isOfficeFile, type TipMoment } from './tipRules'

/** A tip moment as it happened: the saved file's path for `officeFileSaved`. */
export type NotedTipMoment = { moment: TipMoment; path?: string }

/**
 * The tip moment a proactive moment is, if any: an editor opened; an office file's save; the clean
 * end of an agent turn whose changes Version history keeps (the agent feature reads that from the
 * turn's own tool runs and the document's checkpoints, so nothing is carried from one session or
 * turn to another).
 */
export function tipMomentOf(moment: ProactiveMoment): NotedTipMoment | null {
  switch (moment.type) {
    case 'editorOpened':
      return { moment: 'editorOpened' }
    case 'documentSaved':
      return isOfficeFile(moment.path) ? { moment: 'officeFileSaved', path: moment.path } : null
    case 'agentTurnEnded':
      return moment.clean && moment.keptVersions ? { moment: 'aiEditDone' } : null
  }
}
