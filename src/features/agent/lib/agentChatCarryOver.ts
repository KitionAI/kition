/**
 * An earlier version kept the chats' names, pins and unsent drafts in this window's storage, by the workspace's folder
 * and the chat's number. The names and pins are given to the runtime once, each by itself, as the person's own, and go
 * with the chats from then on; a draft goes to its chat once.
 */
import { updateAgentSession, type AgentSession } from '@/api/agent'
import { keptAgentDrafts } from './agentComposerStore'

const storageKey = 'kition.agent.chat-index.v1'
const draftsKey = 'kition.agent.drafts.v1'
/** What else it kept by that number is not carried over, and does not stay. */
const goneKeys = ['kition.agent.chat-history.v1', 'kition.agent.local-sources.v1', 'kition.agent.document-contexts.v2']

type Kept = Record<string, Record<string, { title?: unknown; pinned?: unknown } | null>>

function readKept(): Kept {
  try {
    const kept: unknown = JSON.parse(window.localStorage.getItem(storageKey) || '{}')
    return kept && typeof kept === 'object' ? kept as Kept : {}
  } catch {
    return {}
  }
}

/** Forgets the name and the pin kept for a chat of the workspace `rootPath`: the runtime has them, or the chat is gone. */
export function forgetAgentChatName(rootPath: string, sessionId: number | string) {
  const workspace = rootPath.trim()
  const kept = readKept()
  if (!kept[workspace]) return
  const { [String(sessionId)]: _, ...chats } = kept[workspace]
  const { [workspace]: __, ...others } = kept
  const left = Object.keys(chats).length ? { ...others, [workspace]: chats } : others
  try {
    if (Object.keys(left).length) window.localStorage.setItem(storageKey, JSON.stringify(left))
    else window.localStorage.removeItem(storageKey)
  } catch {
    // It is given to the runtime again at the next start, which has it by then.
  }
}

/**
 * Gives the names and pins kept for the workspace `rootPath` to the runtime, which takes each only when the person gave
 * the chat none since. Whether it took any, so that the chats are to be listed again. One that the runtime could not
 * keep waits for the next start; any other is not sent a second time.
 */
export async function carryOverChatNames(rootPath: string): Promise<boolean> {
  let taken = false
  for (const [key, entry] of Object.entries(readKept()[rootPath.trim()] ?? {})) {
    const id = Number(key)
    const title = typeof entry?.title === 'string' ? entry.title.trim() : ''
    const pinned = entry?.pinned === true
    if (Number.isSafeInteger(id) && id > 0 && (title || pinned)) {
      try {
        await updateAgentSession(id, { ...(title && { own_title: title }), ...(pinned && { pinned }), earlier: true })
        taken = true
      } catch (error: any) {
        // A chat that is gone has no use for its name.
        if (error?.response?.status !== 404) continue
      }
    }
    forgetAgentChatName(rootPath, key)
  }
  return taken
}

/**
 * Gives the drafts kept for the workspace `rootPath` to the chats of it, `sessions`. The id of a chat an earlier
 * version made ends in the number it had there, so a draft never goes to another chat that has the number now.
 */
export function carryOverDrafts(rootPath: string, sessions: AgentSession[]) {
  try {
    for (const key of goneKeys) window.localStorage.removeItem(key)
    const kept = JSON.parse(window.localStorage.getItem(draftsKey) || '{}')
    const drafts = kept[rootPath.trim()]
    if (!drafts) return
    for (const { id, chat_id } of sessions) {
      if (!drafts[id] || Number.parseInt(chat_id?.slice(16) ?? '', 16) !== id) continue
      if (!keptAgentDrafts.read(id)) keptAgentDrafts.write(id, drafts[id])
      delete drafts[id]
    }
    window.localStorage.setItem(draftsKey, JSON.stringify(kept))
  } catch {
    // Without storage there is nothing to carry over.
  }
}
