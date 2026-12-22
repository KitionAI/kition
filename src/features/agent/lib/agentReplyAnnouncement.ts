import type { AgentTurnView } from './agentSessionView'
import { stripAgentDocumentMentions } from './documentMentions'

/** The most of a reply a screen reader is given at once; the rest stays in the conversation. */
const ANNOUNCED_CHARACTERS = 600

/**
 * A reply as a screen reader should hear it: its text without Markdown's marks (fences, headings,
 * emphasis, link targets) or document mentions, on one line, and at most `ANNOUNCED_CHARACTERS` long.
 */
export function agentReplyAnnouncementText(reply: string): string {
  const text = stripAgentDocumentMentions(reply)
    .replace(/```[^\n]*\n?/g, ' ')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/^\s{0,3}(?:#{1,6}|>|[-*+]|\d+[.)])\s+/gm, '')
    .replace(/[*_`~|]+/g, '')
    .replace(/\s+/g, ' ')
    .trim()
  return text.length > ANNOUNCED_CHARACTERS ? `${text.slice(0, ANNOUNCED_CHARACTERS).trimEnd()}…` : text
}

/**
 * The turn whose reply is announced: the one the chat's stream saw end (`liveEndedTurn`, never a turn read from the
 * log), once it has ended with a reply. A reply that came whole in one piece of the stream counts; a turn read as
 * history, on whatever page of the log, does not.
 */
export function agentReplyToAnnounce(turns: AgentTurnView[], liveEndedTurn: number | null): AgentTurnView | null {
  if (liveEndedTurn === null) return null
  const turn = turns.find((each) => each.turn === liveEndedTurn)
  return turn?.end && (turn.reply || turn.partialReply) ? turn : null
}
