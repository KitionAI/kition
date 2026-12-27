import type { AgentSession } from '@/api/agent'

/**
 * What the window's storage keeps of the chats on this computer: drafts, replaced turns, local folders, documents.
 *
 * It is kept by the workspace's identity and the chat's own (`agent-sessions.schema.json`). The number a chat has in
 * the window is only its row in the runtime's database: one made anew from the workspace folders gives that number to
 * another chat.
 */

/**
 * What each chat the runtime told of is kept by, by its number: its identity, and what it is kept by while it has
 * none (a chat of no workspace, or of a folder that takes no `.kition/workspace.json`), where the folder is.
 */
const names = new Map<number, string[]>()
/** The chats whose number an earlier version gave them, and knew them by. */
const earlierChats = new Set<number>()

/** The runtime told of these chats of the workspace `rootPath`: what is kept of them can be read and written from now on. */
export function nameAgentChats(
  rootPath: string,
  sessions: Pick<AgentSession, 'id' | 'chat_id' | 'workspace_id' | 'earlier'>[],
) {
  for (const { id, chat_id, workspace_id, earlier } of sessions) {
    const here = `${rootPath.trim()}/${chat_id || id}`
    names.set(id, workspace_id && chat_id ? [`${workspace_id}/${chat_id}`, here] : [here])
    if (earlier) earlierChats.add(id)
  }
}

/** Whether what an earlier version kept by this number is this chat's. */
export function isEarlierChat(sessionId: number) {
  return earlierChats.has(sessionId)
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
      const value = names.get(sessionId)?.map((name) => valid(chats[name])).find((said) => said !== undefined)
      if (value !== undefined) kept[sessionId] = value
    }
    return kept
  }
  return {
    readAll,
    read: (sessionId: number): T | undefined => readAll([sessionId])[sessionId],
    /**
     * Keeps `value` of the chat; `undefined`, or one that says nothing, forgets what was kept. Whether it is there now:
     * a full storage takes nothing more, and it then lasts until the window closes.
     */
    write: (sessionId: number, value: T | undefined): boolean => {
      const chat = names.get(sessionId)
      if (!chat) return false
      const chats = stored()
      for (const name of chat) delete chats[name]
      const kept = valid(value)
      const text = JSON.stringify(kept === undefined ? chats : { ...chats, [chat[0]]: kept })
      try {
        window.localStorage.setItem(storageKey, text)
        return window.localStorage.getItem(storageKey) === text
      } catch {
        return false
      }
    },
  }
}
