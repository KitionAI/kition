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
 * The turn whose reply should be announced now: the latest turn, once it has ended with a reply,
 * when it was seen running (`seenRunning`) and has not been announced yet (`announced`). A turn read
 * from the log as history was never seen running, so opening a chat announces nothing.
 */
export function agentTurnToAnnounce(
  turns: AgentTurnView[],
  seenRunning: ReadonlySet<number>,
  announced: ReadonlySet<number>,
): AgentTurnView | null {
  const last = turns.at(-1)
  if (!last?.end || !seenRunning.has(last.turn) || announced.has(last.turn)) return null
  return last.reply || last.partialReply ? last : null
}
