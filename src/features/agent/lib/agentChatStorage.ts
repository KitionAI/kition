import type { AgentSession } from '@/api/agent'

/**
 * What the window's storage keeps of the chats on this computer: drafts, replaced turns, local folders, documents.
 *
 * It is kept by the workspace's identity and the chat's own (`agent-sessions.schema.json`). The number a chat has in
 * the window is only its row in the runtime's database: one made anew from the workspace folders gives that number to
 * another chat.
 */

/** The identity of each chat the runtime told of, by its number. */
const identities = new Map<number, string>()

/** The runtime told of these chats: what is kept of them can be read and written from now on. */
export function nameAgentChats(sessions: Pick<AgentSession, 'id' | 'chat_id' | 'workspace_id'>[]) {
  for (const session of sessions) {
    if (session.workspace_id && session.chat_id) identities.set(session.id, `${session.workspace_id}/${session.chat_id}`)
  }
}

/** One kind of thing kept of each chat, under `storageKey`. `valid` answers what a stored value says, if anything. */
export function agentChatStorage<T>(storageKey: string, valid: (value: unknown) => T | undefined) {
  const stored = (): Record<string, unknown> => {
    try {
      const parsed: unknown = JSON.parse(window.localStorage.getItem(storageKey) || '{}')
      return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? parsed as Record<string, unknown> : {}
    } catch {
      return {}
    }
  }
  /** What is kept of each of these chats, by its number. */
  const readAll = (sessionIds: number[]) => {
    const chats = stored()
    const kept: Record<number, T> = {}
    for (const sessionId of sessionIds) {
      const value = valid(chats[identities.get(sessionId) ?? ''])
      if (value !== undefined) kept[sessionId] = value
    }
    return kept
  }
  return {
    readAll,
    read: (sessionId: number): T | undefined => readAll([sessionId])[sessionId],
    /** Keeps `value` of the chat; `undefined`, or one that says nothing, forgets what was kept. */
    write: (sessionId: number, value: T | undefined) => {
      const chat = identities.get(sessionId)
      if (chat === undefined) return
      const { [chat]: _, ...others } = stored()
      const kept = valid(value)
      try {
        window.localStorage.setItem(storageKey, JSON.stringify(kept === undefined ? others : { ...others, [chat]: kept }))
      } catch {
        // Without storage it lasts until the window closes.
      }
    },
  }
}
