/**
 * An earlier version kept the chats' names and pins in this window's storage, by workspace and by the chat's number
 * there. They are given to the runtime once, each by itself, as the person's own, and go with the chats from then on.
 */
import { updateAgentSession } from '@/api/agent'

const storageKey = 'kition.agent.chat-index.v1'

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
