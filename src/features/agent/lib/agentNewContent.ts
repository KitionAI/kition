/**
 * Where content the person has not seen starts in a chat they scrolled up in: what the chat showed when they left the
 * latest content (its turns, and how far the last turn's reply had come), and from it the first content that came in
 * after: a new turn, or the next paragraph of the reply they were reading.
 */
import type { AgentLiveAttempt, AgentSessionView, AgentTurnView } from './agentSessionView'

/** What a chat showed when the person left its latest content. */
export type AgentContentMark = { turns: number; step: number | null; textLength: number }

/** The first content not seen: before turn `turn` (`offset` null), or in its reply from about `offset` characters on. */
export type AgentNewContentAnchor = { turn: number; offset: number | null }

/** The reply text a turn shows last: what streams now, else its reply or the part of one that came. */
function agentTurnShownText(turn: AgentTurnView, live: AgentLiveAttempt | null) {
  if (live?.turn === turn.turn && live.text) return live.text
  return turn.reply || turn.partialReply || ''
}

export function agentContentMark(view: AgentSessionView): AgentContentMark {
  const last = view.turns.at(-1)
  const live = last && view.live?.turn === last.turn ? view.live : null
  return { turns: view.turns.length, step: live?.step ?? null, textLength: last ? agentTurnShownText(last, view.live).length : 0 }
}

/** The first content `view` shows that was not there at `mark`; null while only the turn's activity grew. */
export function agentNewContentAnchor(view: AgentSessionView, mark: AgentContentMark): AgentNewContentAnchor | null {
  const last = view.turns[mark.turns - 1]
  if (last) {
    const live = view.live?.turn === last.turn ? view.live : null
    // Another step of the turn streams a reply of its own: all of it is new.
    if (live && mark.step !== null && live.step !== mark.step) return { turn: last.turn, offset: 0 }
    if (agentTurnShownText(last, view.live).length > mark.textLength) return { turn: last.turn, offset: mark.textLength }
  }
  const next = view.turns[mark.turns]
  return next ? { turn: next.turn, offset: null } : null
}

/**
 * Where the part of `text` not seen starts, `seen` characters having been seen: 0 when nothing was, else the start of
 * the first paragraph after them (outside a code block, with text after it); null while there is none yet.
 */
export function agentUnseenTextStart(text: string, seen: number): number | null {
  if (seen <= 0) return 0
  const breaks = /\n[ \t]*\n\s*/g
  breaks.lastIndex = Math.max(0, seen - 2)
  for (let found = breaks.exec(text); found; found = breaks.exec(text)) {
    const start = found.index + found[0].length
    if (start < seen) continue
    if (start >= text.length) return null
    // A blank line inside a fenced code block is not a paragraph's end.
    if ((text.slice(0, start).match(/^\s*(?:```|~~~)/gm)?.length ?? 0) % 2 === 0) return start
  }
  return null
}
