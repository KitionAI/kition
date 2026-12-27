/**
 * An earlier version kept what it knew of the chats in this window's storage, by the workspace's folder and the chat's
 * number. The names and pins are given to the runtime once, each by itself, as the person's own, and go with the chats
 * from then on; an unsent draft goes to its chat once. An entry is taken away only when what it said is where it
 * belongs, so whatever is not certain stays as that version left it.
 *
 * The number says which chat it was only in the database that version filled (`earlier` of a session): in one made anew,
 * and on another computer, another chat has it.
 */
import { updateAgentSession, type AgentSession } from '@/api/agent'
import { keptAgentDrafts } from './agentComposerStore'

const namesKey = 'kition.agent.chat-index.v1'
const draftsKey = 'kition.agent.drafts.v1'
/** What else it kept so, which nothing reads any more: replaced turns, local folders, documents. */
const unreadKeys = ['kition.agent.chat-history.v1', 'kition.agent.local-sources.v1', 'kition.agent.document-contexts.v2']

type Kept<T> = Record<string, Record<string, T>>

function readKept<T>(storageKey: string): Kept<T> {
  try {
    const kept: unknown = JSON.parse(window.localStorage.getItem(storageKey) || '{}')
    return kept && typeof kept === 'object' ? kept as Kept<T> : {}
  } catch {
    return {}
  }
}

/** Takes away one entry: of the chat `sessionId` of the workspace `rootPath`. */
function takeAway(storageKey: string, rootPath: string, sessionId: number | string) {
  const workspace = rootPath.trim()
  const kept = readKept(storageKey)
  if (!kept[workspace] || !(String(sessionId) in kept[workspace])) return
  const { [String(sessionId)]: _, ...chats } = kept[workspace]
  const { [workspace]: __, ...others } = kept
  const left = Object.keys(chats).length ? { ...others, [workspace]: chats } : others
  try {
    if (Object.keys(left).length) window.localStorage.setItem(storageKey, JSON.stringify(left))
    else window.localStorage.removeItem(storageKey)
  } catch {
    // It is carried over again at the next start, and is there by then.
  }
}

/** Forgets the name and the pin kept for a chat of the workspace `rootPath`: the runtime has them. */
export function forgetAgentChatName(rootPath: string, sessionId: number | string) {
  takeAway(namesKey, rootPath, sessionId)
}

/** The person deleted the chat `sessionId` of the workspace `rootPath`, which an earlier version knew by that number. */
export function forgetEarlierChat(rootPath: string, sessionId: number) {
  for (const key of [namesKey, draftsKey, ...unreadKeys]) takeAway(key, rootPath, sessionId)
}

/**
 * Gives the names and pins kept for the workspace `rootPath` to the runtime, which takes each only when the person gave
 * the chat none since. Whether it took any, so that the chats are to be listed again. One that it did not say was for
 * the chat with that number stays.
 */
export async function carryOverChatNames(rootPath: string): Promise<boolean> {
  let taken = false
  for (const [key, entry] of Object.entries(readKept<{ title?: unknown; pinned?: unknown } | null>(namesKey)[rootPath.trim()] ?? {})) {
    const id = Number(key)
    const title = typeof entry?.title === 'string' ? entry.title.trim() : ''
    const pinned = entry?.pinned === true
    if (Number.isSafeInteger(id) && id > 0 && (title || pinned)) {
      try {
        const change = { ...(title && { own_title: title }), ...(pinned && { pinned }), earlier: true }
        if (!(await updateAgentSession(id, change)).earlier) continue
        taken = true
      } catch {
        continue
      }
    }
    forgetAgentChatName(rootPath, key)
  }
  return taken
}

/** Gives the drafts kept for the workspace `rootPath` to the chats of it, `sessions`. One written since stays, and so does the kept one. */
export function carryOverDrafts(rootPath: string, sessions: AgentSession[]) {
  const drafts = readKept<unknown>(draftsKey)[rootPath.trim()]
  if (!drafts) return
  for (const { id, earlier } of sessions) {
    const draft = drafts[id]
    if (!earlier || typeof draft !== 'string' || !draft) continue
    const now = keptAgentDrafts.read(id)
    if (now === draft || (!now && keptAgentDrafts.write(id, draft))) takeAway(draftsKey, rootPath, id)
  }
}
