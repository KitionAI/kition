/**
 * Undo of one agent turn on one document, decided from the document's version history. A turn's writes to an open
 * document save it, and each save records a checkpoint of the agent's (origin `agent`); before the first of them the
 * kit host records the document as it was when no checkpoint held it yet (`checkpointBeforeAgentWrite`). So the
 * turn's "before" is the checkpoint just before its first agent checkpoint, and its "after" is its last one.
 *
 * The rule is conservative: a turn is put back only while the document is still exactly as the turn left it (no
 * checkpoint after the turn's last, and its version now is that checkpoint's). Otherwise putting it back would also
 * take away what was done since, so only Compare is offered. A turn that wrote to the agent's draft is undone by
 * discarding the draft, which never touched the document.
 *
 * A whole session's writes (an agent's terminal session, which may run for long and be restarted) are put back the
 * same way, its checkpoints matched to each of its writes rather than to the span from its first to its last: an
 * agent checkpoint between them that none of its writes made is another agent's, and then only Compare is offered.
 */
import type { KitCheckpoint } from '@kition/sdk/protocol'

/** How far a checkpoint's time may lie outside the turn's writes and still be theirs (the store's clock rounds). */
const SLACK_MS = 1000

/** The checkpoints of one turn on one document. */
export type AgentTurnCheckpoints = {
  /** The document as the turn found it; `null` when no checkpoint holds it. */
  before: KitCheckpoint | null
  /** The document as the turn left it; `null` when the turn recorded none (it did not save, or the store keeps none). */
  after: KitCheckpoint | null
  /**
   * Checkpoints recorded after `after`, or between the turn's own: `person` when any is not the agent's,
   * `other-agent` when one between is an agent's that none of the writes made.
   */
  later: 'none' | 'agent' | 'person' | 'other-agent'
}

/** When one write ran (ms since the epoch). */
export type AgentWriteSpan = { from: number; to: number }

/**
 * The turn's checkpoints among `entries` (newest first, as the store lists them), the turn's writes of the document
 * having run from `from` to `to` (ms since the epoch). With `writes` (each write's own span), a checkpoint is the
 * turn's only when one of them made it.
 */
export function agentTurnCheckpoints(
  entries: readonly KitCheckpoint[],
  from: number,
  to: number,
  writes?: readonly AgentWriteSpan[],
): AgentTurnCheckpoints {
  const oldestFirst = [...entries].sort((a, b) => a.time - b.time)
  const spans = writes?.length ? writes : [{ from, to }]
  const mine = (entry: KitCheckpoint) => entry.origin === 'agent'
    && spans.some((span) => entry.time >= span.from - SLACK_MS && entry.time <= span.to + SLACK_MS)
  const first = oldestFirst.findIndex(mine)
  if (first < 0) return { before: null, after: null, later: 'none' }
  let last = first
  for (let index = first; index < oldestFirst.length; index += 1) if (mine(oldestFirst[index])) last = index
  const between = oldestFirst.slice(first, last + 1).filter((entry) => !mine(entry))
  const after = oldestFirst.slice(last + 1)
  const others = [...between, ...after]
  const later = !others.length ? 'none'
    : between.some((entry) => entry.origin !== 'agent') || after.some((entry) => entry.origin !== 'agent') ? 'person'
      : between.length ? 'other-agent'
        : 'agent'
  return { before: oldestFirst[first - 1] ?? null, after: oldestFirst[last], later }
}

/** What Undo this turn does for one document. */
export type AgentTurnUndo =
  /** Discard the agent's draft: the turn wrote only to it. */
  | { action: 'discard-draft' }
  /** Put `checkpoint` (the turn's "before") back as one new change. */
  | { action: 'restore'; checkpoint: KitCheckpoint }
  /** The document changed after the turn: only Compare is offered. */
  | { action: 'compare-only'; reason: 'person-edits' | 'later-turn' | 'other-agent' }
  /** The history keeps no version from before or after the turn, or the document cannot be read now. */
  | { action: 'unavailable'; reason: 'no-checkpoint' | 'not-open' }

/**
 * Undo this turn for one document: in Draft mode, discard the draft; in Live mode, restore the turn's "before" only
 * while the document is as the turn left it (`version` is its version now, `null` when it cannot be read).
 */
export function decideAgentTurnUndo({ mode, checkpoints, version }: {
  mode: 'live' | 'draft'
  checkpoints: AgentTurnCheckpoints
  version: string | null
}): AgentTurnUndo {
  if (mode === 'draft') return { action: 'discard-draft' }
  const { before, after, later } = checkpoints
  if (!before || !after) return { action: 'unavailable', reason: 'no-checkpoint' }
  if (later === 'person') return { action: 'compare-only', reason: 'person-edits' }
  if (later === 'other-agent') return { action: 'compare-only', reason: 'other-agent' }
  if (later === 'agent') return { action: 'compare-only', reason: 'later-turn' }
  if (version === null) return { action: 'unavailable', reason: 'not-open' }
  // Unsaved edits since the turn's last save: the person's.
  if (version !== after.version) return { action: 'compare-only', reason: 'person-edits' }
  return { action: 'restore', checkpoint: before }
}
