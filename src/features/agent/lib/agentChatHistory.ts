/**
 * What AI Chat keeps about a chat's own history on this computer: the turns an edited or regenerated message
 * replaced, and, for a chat branched from another, the conversation up to the branch point. The runtime keeps every
 * turn of a session and cannot copy a session, so both live here, by workspace, in this browser profile's storage.
 */
import type { AgentSessionView, AgentTurnView } from './agentSessionView'

const storageKey = 'kition.agent.chat-history.v1'
/** The longest transcript a branch carries; older messages give way first. */
const TRANSCRIPT_LIMIT = 40_000
/** How much of each replaced message the agent is reminded of. */
const REPLACED_EXCERPT = 200

export type AgentTranscriptMessage = { role: 'user' | 'assistant'; text: string }

/** Turns `from` to `to` (inclusive) that a later message replaced. */
type AgentReplacedTurns = { from: number; to: number }

export type AgentChatHistory = {
  replaced: AgentReplacedTurns[]
  /** The chat this one was branched from, and its conversation up to the branch point. */
  branch?: { title: string; transcript: AgentTranscriptMessage[] }
}

type Stored = Record<string, Record<string, AgentChatHistory>>

function readStored(): Stored {
  if (typeof window === 'undefined') return {}
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(storageKey) || '{}')
    return parsed && typeof parsed === 'object' ? parsed as Stored : {}
  } catch {
    return {}
  }
}

function isTranscript(value: unknown): value is AgentTranscriptMessage[] {
  return Array.isArray(value) && value.every((message) => (
    message && (message.role === 'user' || message.role === 'assistant') && typeof message.text === 'string'
  ))
}

function validHistory(value: unknown): AgentChatHistory | null {
  if (!value || typeof value !== 'object') return null
  const { replaced, branch } = value as Partial<AgentChatHistory>
  const runs = Array.isArray(replaced)
    ? replaced.filter((run) => Number.isInteger(run?.from) && Number.isInteger(run?.to) && run.from <= run.to)
    : []
  const origin = branch && typeof branch.title === 'string' && isTranscript(branch.transcript) ? branch : undefined
  return runs.length || origin ? { replaced: runs, ...(origin ? { branch: origin } : {}) } : null
}

/** The chat histories of a workspace's chats, by session id. */
export function readAgentChatHistoriesForWorkspace(rootPath: string): Record<number, AgentChatHistory> {
  const workspaceKey = String(rootPath || '').trim()
  if (!workspaceKey) return {}
  const histories: Record<number, AgentChatHistory> = {}
  for (const [sessionId, value] of Object.entries(readStored()[workspaceKey] || {})) {
    const id = Number(sessionId)
    const history = validHistory(value)
    if (Number.isFinite(id) && id > 0 && history) histories[id] = history
  }
  return histories
}

/** Keeps one chat's history; `undefined` forgets it. */
export function writeAgentChatHistoryForSession(rootPath: string, sessionId: number, history: AgentChatHistory | undefined) {
  const workspaceKey = String(rootPath || '').trim()
  if (!workspaceKey || typeof window === 'undefined') return
  const stored = readStored()
  const chats = { ...(stored[workspaceKey] || {}) }
  if (history) chats[String(sessionId)] = history
  else delete chats[String(sessionId)]
  if (Object.keys(chats).length) stored[workspaceKey] = chats
  else delete stored[workspaceKey]
  try {
    window.localStorage.setItem(storageKey, JSON.stringify(stored))
  } catch {
    // Without storage the history lasts until the app closes.
  }
}

/** The history with turns `from` to the session's latest turn replaced. */
export function replaceAgentTurns(history: AgentChatHistory | undefined, from: number, to: number): AgentChatHistory {
  const replaced = (history?.replaced ?? []).filter((run) => run.from < from)
  return { ...history, replaced: [...replaced, { from, to: Math.max(from, to) }] }
}

function isReplacedTurn(history: AgentChatHistory | undefined, turn: number) {
  return Boolean(history?.replaced.some((run) => turn >= run.from && turn <= run.to))
}

/** The conversation's turns in order, with each stretch of replaced turns as one group where it was. */
export type AgentConversationPart =
  | { kind: 'turn'; turn: AgentTurnView; index: number }
  | { kind: 'replaced'; turns: AgentTurnView[] }

export function agentConversationParts(turns: AgentTurnView[], history: AgentChatHistory | undefined): AgentConversationPart[] {
  const parts: AgentConversationPart[] = []
  turns.forEach((turn, index) => {
    const last = parts.at(-1)
    if (!isReplacedTurn(history, turn.turn)) parts.push({ kind: 'turn', turn, index })
    else if (last?.kind === 'replaced') last.turns.push(turn)
    else parts.push({ kind: 'replaced', turns: [turn] })
  })
  return parts
}

function turnMessages(turn: AgentTurnView): AgentTranscriptMessage[] {
  const messages: AgentTranscriptMessage[] = []
  if (turn.source === 'user' && turn.userText.trim()) messages.push({ role: 'user', text: turn.userText.trim() })
  const reply = (turn.reply || turn.partialReply || '').trim()
  if (reply) messages.push({ role: 'assistant', text: reply })
  return messages
}

/**
 * The conversation up to and including turn `upTo`, as a person sees it: the branch it came from, then each turn
 * that was not replaced, oldest first. Over the limit, the oldest messages are left out.
 */
export function agentTranscriptUpTo(view: AgentSessionView, history: AgentChatHistory | undefined, upTo: number): AgentTranscriptMessage[] {
  const messages = [
    ...(history?.branch?.transcript ?? []),
    ...view.turns
      .filter((turn) => turn.turn <= upTo && !isReplacedTurn(history, turn.turn))
      .flatMap(turnMessages),
  ]
  let size = 0
  let start = messages.length
  while (start > 0 && size + messages[start - 1].text.length <= TRANSCRIPT_LIMIT) {
    start -= 1
    size += messages[start].text.length
  }
  return messages.slice(start)
}

/** The transcript as plain text, for the agent. */
function agentTranscriptText(transcript: AgentTranscriptMessage[]) {
  return transcript.map((message) => `${message.role === 'user' ? 'User' : 'Assistant'}: ${message.text}`).join('\n\n')
}

/**
 * What the agent is told with a message of this chat about its history: the conversation it was branched from, and
 * the earlier messages the person replaced (so their replies do not count). Empty when there is nothing to say.
 * An agent on this computer keeps its own history, so it hears each of these once: the branch with the chat's first
 * message, the replaced messages with the message that replaced them (`replacing`).
 */
export function agentChatPromptContext(input: {
  view: AgentSessionView
  history: AgentChatHistory | undefined
  external: boolean
  replacing: boolean
}): string {
  const { view, history, external, replacing } = input
  const sections: string[] = []
  const branch = history?.branch
  if (branch?.transcript.length && (!external || view.turns.length === 0)) {
    sections.push([
      'This chat continues a conversation from another chat. The conversation so far:',
      '<conversation>',
      agentTranscriptText(branch.transcript),
      '</conversation>',
    ].join('\n'))
  }
  if (history?.replaced.length && (!external || replacing)) {
    const replaced = view.turns
      .filter((turn) => isReplacedTurn(history, turn.turn) && turn.source === 'user' && turn.userText.trim())
      .map((turn) => `- ${turn.userText.trim().slice(0, REPLACED_EXCERPT)}`)
    if (replaced.length) {
      sections.push([
        'The person replaced these earlier messages of this chat with a later one; disregard them and the replies to them:',
        ...replaced,
      ].join('\n'))
    }
  }
  return sections.join('\n\n')
}
