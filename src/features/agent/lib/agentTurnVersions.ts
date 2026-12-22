/**
 * Whether every change an agent turn made can be compared and undone in Version history: the turn changed at least one
 * document, each only by writes it saved live, and each document's checkpoints hold the version before the turn and
 * the one its saves left, with nothing since (`agentTurnCheckpoints`). A turn that made or exported a file, wrote the
 * agent's draft or left a write unsaved, or changed a document whose store keeps no such versions, has a change
 * Version history cannot put back.
 *
 * A turn's checkpoints are told apart by their origin (`agent`) and time: the span of the turn's own saved writes of
 * the document, never of its reads. The store records no turn on a checkpoint, so an agent save of the same document
 * by another chat within that span would be taken for this turn's.
 */
import { documentCheckpoints } from '@/features/history/public'
import type { AgentToolRun, AgentTurnView } from './agentSessionView'
import { modifiedPaths } from './agentEventEffects'
import { wroteDraft } from './agentTurnChanges'
import { agentKitToolOf } from './agentTurnSummary'
import { agentTurnCheckpoints } from './agentTurnUndo'

type Fields = Record<string, unknown>

function fields(value: unknown): Fields {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Fields : {}
}

/** A document the turn wrote: the span of its saved writes, and whether every write of it was saved live. */
type Written = { from: number; to: number; saved: boolean }

/** The documents one completed run wrote, and whether it saved them live; none for a read. */
function writesOf(run: AgentToolRun): { paths: string[]; saved: boolean } {
  const kitTool = agentKitToolOf(run.name, run.arguments)
  if (!kitTool) return { paths: modifiedPaths(run), saved: true }
  const input = fields(run.arguments)
  const output = fields(run.output)
  const path = typeof output.path === 'string' && output.path ? output.path : typeof input.path === 'string' ? input.path : ''
  const writes = kitTool.action === 'run'
    || (kitTool.action === 'batch' && Array.isArray(input.ops) && input.ops.length > 0)
    || kitTool.action === 'create'
    || kitTool.action === 'export'
  if (!writes || !path) return { paths: [], saved: true }
  // A file made or exported has no version before the turn; a draft's or an unsaved write is not in the history.
  const saved = (kitTool.action === 'run' || kitTool.action === 'batch') && output.saved === true && !wroteDraft(input, output)
  return { paths: [path], saved }
}

/** The documents the turn wrote, by path. */
function turnWrites(turn: AgentTurnView): Map<string, Written> {
  const written = new Map<string, Written>()
  for (const run of turn.toolRuns) {
    if (run.status !== 'completed') continue
    const { paths, saved } = writesOf(run)
    for (const path of paths) {
      const known = written.get(path)
      const end = run.endedAt ?? run.startedAt
      written.set(path, known
        ? { from: Math.min(known.from, run.startedAt), to: Math.max(known.to, end), saved: known.saved && saved }
        : { from: run.startedAt, to: end, saved })
    }
  }
  return written
}

/** `expectedRoot`: the workspace the turn ran in; a read of another one (switched meanwhile) fails. */
export async function agentTurnKeptVersions(turn: AgentTurnView, options: { expectedRoot?: string } = {}): Promise<boolean> {
  const written = turnWrites(turn)
  if (!written.size || [...written.values()].some((each) => !each.saved)) return false
  for (const [path, { from, to }] of written) {
    const { before, after, later } = agentTurnCheckpoints(await documentCheckpoints(path, options), from, to)
    if (!before || !after || later !== 'none') return false
  }
  return true
}
