import type { ProactiveMoment } from '@/features/proactive/public'
import { isOfficeFile, type TipMoment } from './tipRules'

/**
 * Follows the proactive moments (`subscribeProactiveMoments`) and answers the tip moment each one
 * is, if any: an editor opened; an office file's save; and the clean end of an agent turn that
 * changed a document (its tools wrote one, or a kit reported an agent's change since the last turn
 * ended), when the agent is done and the gate no longer held by it.
 */
export function createTipMomentTracker(): (moment: ProactiveMoment) => TipMoment | null {
  let agentEditedDocument = false
  return (moment) => {
    switch (moment.type) {
      case 'editorOpened':
        return 'editorOpened'
      case 'documentSaved':
        return isOfficeFile(moment.path) ? 'officeFileSaved' : null
      case 'agentDocumentEdit':
        agentEditedDocument = true
        return null
      case 'agentTurnEnded': {
        const edited = agentEditedDocument || moment.editedDocuments
        agentEditedDocument = false
        return moment.clean && edited ? 'aiEditDone' : null
      }
    }
  }
}
