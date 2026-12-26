/**
 * An earlier version kept the chats' names and pins in this window's storage, by workspace and by the chat's number
 * there. They are given to the runtime once for each workspace, as the person's own, and go with the chats from then on.
 */
import { listAgentSessions, updateAgentSession } from '@/api/agent'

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

function forgetWorkspace(workspace: string) {
  const { [workspace]: _, ...others } = readKept()
  if (Object.keys(others).length) window.localStorage.setItem(storageKey, JSON.stringify(others))
  else window.localStorage.removeItem(storageKey)
}

/**
 * Gives the names and pins kept for the workspace `rootPath` to the runtime; a name or a pin the runtime has already
 * stays. Whether the chats are to be listed again. What the runtime could not keep waits for the next start.
 */
export async function carryOverChatNames(rootPath: string): Promise<boolean> {
  const workspace = rootPath.trim()
  const entries = Object.entries(readKept()[workspace] ?? {})
  if (!entries.length) return false
  let failed = false
  try {
    const listed = new Map((await listAgentSessions()).items.map((session) => [String(session.id), session]))
    for (const [id, entry] of entries) {
      const title = typeof entry?.title === 'string' ? entry.title.trim() : ''
      try {
        let session = listed.get(id)
        // An older chat was listed for its pin: the answer says what it is called.
        if (entry?.pinned === true && !session?.pinned) session = await updateAgentSession(Number(id), { pinned: true })
        if (title && !session?.own_title && title !== session?.title) await updateAgentSession(Number(id), { own_title: title })
      } catch (error: any) {
        // A chat that is gone has no use for its name.
        failed ||= error?.response?.status !== 404
      }
    }
    if (!failed) forgetWorkspace(workspace)
  } catch {
    return false
  }
  return true
}
