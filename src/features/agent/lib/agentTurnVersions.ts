/**
 * Whether an agent turn's changes can be undone and compared in Version history: a document it changed live (not its
 * draft) keeps both the version before the turn and the one it left (`agentTurnCheckpoints`). A turn whose documents
 * keep no such versions (a new document, a format or a store that keeps none) has nothing there to undo or compare.
 */
import { documentCheckpoints } from '@/features/history/public'
import type { AgentTurnView } from './agentSessionView'
import { agentTurnChanges } from './agentTurnChanges'
import { agentTurnCheckpoints } from './agentTurnUndo'

export async function agentTurnKeptVersions(turn: AgentTurnView): Promise<boolean> {
  for (const changes of agentTurnChanges(turn)) {
    if (changes.mode !== 'live') continue
    const entries = await documentCheckpoints(changes.path).catch(() => [])
    const { before, after } = agentTurnCheckpoints(entries, changes.firstAt, changes.lastAt)
    if (before && after) return true
  }
  return false
}
