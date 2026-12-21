/**
 * What AI Chat keeps about each chat on this computer, for its history: the chat's title (taken from its first message,
 * or the one the person gave it) and whether it is pinned. The runtime names a chat only after its first reply and has
 * no rename, so both live here, by workspace, in this browser profile's storage. Also the pure parts of the history's
 * search: a chat's searchable text and the part of a title or a message that matches.
 */
import type { AgentSession } from '@/api/agent'
import type { AgentChatHistory } from './agentChatHistory'
import type { AgentSessionView } from './agentSessionView'

const storageKey = 'kition.agent.chat-index.v1'

/** The title the runtime gives a chat it has not named yet (`kition-agent`, `create_session`). */
const RUNTIME_UNTITLED = 'New chat'
/** The longest title taken from a first message; a longer message is cut at a word, with an ellipsis. */
const TITLE_LIMIT = 48
/** How much of a message shows on each side of a match. */
const SNIPPET_CONTEXT = 32

export type AgentChatIndexEntry = { title?: string; pinned?: boolean }

type Stored = Record<string, Record<string, AgentChatIndexEntry>>

function readStored(): Stored {
  if (typeof window === 'undefined') return {}
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(storageKey) || '{}')
    return parsed && typeof parsed === 'object' ? parsed as Stored : {}
  } catch {
    return {}
  }
}

function validEntry(value: unknown): AgentChatIndexEntry | null {
  if (!value || typeof value !== 'object') return null
  const { title, pinned } = value as AgentChatIndexEntry
  const entry: AgentChatIndexEntry = {}
  if (typeof title === 'string' && title.trim()) entry.title = title.trim()
  if (pinned === true) entry.pinned = true
  return entry.title || entry.pinned ? entry : null
}

/** The chats pinned in a workspace's history, listed however old they are. */
export function pinnedAgentChatIds(rootPath: string): number[] {
  return Object.entries(readAgentChatIndexForWorkspace(rootPath))
    .filter(([, entry]) => entry.pinned)
    .map(([sessionId]) => Number(sessionId))
}

/** The titles and pins of a workspace's chats, by session id. */
export function readAgentChatIndexForWorkspace(rootPath: string): Record<number, AgentChatIndexEntry> {
  const workspaceKey = String(rootPath || '').trim()
  if (!workspaceKey) return {}
  const entries: Record<number, AgentChatIndexEntry> = {}
  for (const [sessionId, value] of Object.entries(readStored()[workspaceKey] || {})) {
    const id = Number(sessionId)
    const entry = validEntry(value)
    if (Number.isFinite(id) && id > 0 && entry) entries[id] = entry
  }
  return entries
}

/** Keeps one chat's title and pin; an empty entry (or `undefined`, for a deleted chat) is forgotten. */
export function writeAgentChatIndexEntry(rootPath: string, sessionId: number, entry: AgentChatIndexEntry | undefined) {
  const workspaceKey = String(rootPath || '').trim()
  if (typeof window === 'undefined' || !workspaceKey || !Number.isFinite(sessionId) || sessionId <= 0) return
  const stored = readStored()
  const entries = { ...(stored[workspaceKey] || {}) }
  const valid = entry ? validEntry(entry) : null
  if (valid) entries[String(sessionId)] = valid
  else delete entries[String(sessionId)]
  if (Object.keys(entries).length) stored[workspaceKey] = entries
  else delete stored[workspaceKey]
  try {
    window.localStorage.setItem(storageKey, JSON.stringify(stored))
  } catch {
    // Without storage a title lasts until the app closes.
  }
}

/**
 * A line without its Markdown marks: a heading, quote or list mark, code backticks, and the marks around emphasis
 * (`**bold**`, `_word_`, `~~gone~~`). Marks inside a word stay, so `q3_sales.xlsx` and `snake_case` keep theirs.
 */
function withoutMarkdown(line: string) {
  return line
    .replace(/^\s*(?:#{1,6}\s+|>\s*|[-*+]\s+|\d+[.)]\s+)/, '')
    .replace(/`+/g, '')
    .replace(/~~(?=\S)(.*?\S)~~/g, '$1')
    .replace(/(\*\*?)(?=\S)(.*?\S)\1/g, '$2')
    .replace(/(^|[^\p{L}\p{N}_])(__?)(?=\S)(.*?\S)\2(?![\p{L}\p{N}_])/gu, '$1$3')
}

/**
 * A chat's title from its first message, without asking a model: the message's first line, with a referenced
 * document as its file name and Markdown marks left out, cut at a word near 48 characters.
 */
export function agentChatTitleFromMessage(message: string): string {
  // A referenced document's name is kept as written: its marks are not Markdown.
  const names: string[] = []
  const line = message
    .replace(/@\{([^}\n]+)\}/g, (_, path: string) => `\uE000${names.push(path.trim().split('/').pop() || '') - 1}\uE000`)
    .split('\n')
    .map((each) => withoutMarkdown(each)
      .replace(/\uE000(\d+)\uE000/g, (_, index: string) => names[Number(index)])
      .replace(/\s+/g, ' ')
      .trim())
    .find(Boolean) || ''
  const characters = Array.from(line)
  if (characters.length <= TITLE_LIMIT) return line
  // One character more, so a word that ends at the limit is kept whole.
  const cut = characters.slice(0, TITLE_LIMIT + 1).join('')
  const space = cut.lastIndexOf(' ')
  const kept = space >= TITLE_LIMIT * 0.6 ? cut.slice(0, space) : characters.slice(0, TITLE_LIMIT).join('')
  return `${kept.trimEnd()}…`
}

/** A chat's title: the one kept here, else the runtime's once it has named the chat; empty for an untitled chat. */
export function agentChatTitle(session: Pick<AgentSession, 'title'>, entry: AgentChatIndexEntry | undefined): string {
  const own = entry?.title?.trim()
  if (own) return own
  const runtime = (session.title || '').trim()
  return runtime === RUNTIME_UNTITLED ? '' : runtime
}

/**
 * A logged message of the person's without what Kition put before it for an agent on this computer: the
 * `<kition-context>` block the runtime logs with the message (`external_prompt` in `kition-agent`'s `session.rs`).
 */
function personsText(userText: string) {
  return userText.replace(/^<kition-context>\n[\s\S]*?\n<\/kition-context>\n\n/, '')
}

/** The first message the person sent in a chat, as they wrote it. */
export function agentChatFirstMessage(view: AgentSessionView | undefined): string {
  for (const turn of view?.turns ?? []) {
    const text = turn.source === 'user' ? personsText(turn.userText) : ''
    if (text.trim()) return text
  }
  return ''
}

/**
 * What a chat's search reads, as the chat shows it, oldest first: the conversation it was branched from, then the
 * person's messages and the agent's replies.
 */
export function agentChatText(view: AgentSessionView | undefined, history?: AgentChatHistory): string {
  return [
    ...(history?.branch?.transcript ?? []).map((message) => message.text),
    ...(view?.turns ?? []).flatMap((turn) => [turn.source === 'user' ? personsText(turn.userText) : '', turn.reply || turn.partialReply || '']),
  ]
    .map((text) => text.trim())
    .filter(Boolean)
    .join('\n')
}

/** A text with its matching part apart, to draw the match highlighted. */
export type AgentChatHighlight = { before: string; match: string; after: string }

/** How a chat matches a search: in its title, or in a message (with the words around the match). */
export type AgentChatMatch = { title: AgentChatHighlight | null; snippet: AgentChatHighlight | null }

function findIn(text: string, query: string): [number, number] | null {
  const lower = text.toLowerCase()
  const index = lower.indexOf(query)
  if (index < 0) return null
  // A letter whose lower case has another length (rare) would shift the range: highlight from the match on.
  return lower.length === text.length ? [index, index + query.length] : [0, text.length]
}

/** Whether a chat matches `query`, ignoring case, in its title or else in its messages; null when it does not. */
export function matchAgentChat(title: string, content: string, query: string): AgentChatMatch | null {
  const needle = query.trim().replace(/\s+/g, ' ').toLowerCase()
  if (!needle) return { title: null, snippet: null }
  const inTitle = findIn(title, needle)
  if (inTitle) {
    return { title: { before: title.slice(0, inTitle[0]), match: title.slice(...inTitle), after: title.slice(inTitle[1]) }, snippet: null }
  }
  const flat = content.replace(/\s+/g, ' ')
  const inContent = findIn(flat, needle)
  if (!inContent) return null
  const [start, end] = inContent
  // About 32 characters on each side, cut between words where there is a space to cut at.
  let from = Math.max(0, start - SNIPPET_CONTEXT)
  let to = Math.min(flat.length, end + SNIPPET_CONTEXT)
  const firstSpace = flat.slice(from, start).indexOf(' ')
  if (from > 0 && firstSpace >= 0) from += firstSpace + 1
  const lastSpace = flat.slice(end, to).lastIndexOf(' ')
  if (to < flat.length && lastSpace > 0) to = end + lastSpace
  return {
    title: null,
    snippet: {
      before: `${from > 0 ? '…' : ''}${flat.slice(from, start).trimStart()}`,
      match: flat.slice(start, end),
      after: `${flat.slice(end, to).trimEnd()}${to < flat.length ? '…' : ''}`,
    },
  }
}
