/**
 * The names and pins on their way to the runtime. A chat's go one after another, so that it ends as the person left it.
 */
import { updateAgentSession, type AgentSession, type AgentSessionChange } from '@/api/agent'

type ChatWrites = {
  /** What the runtime has of the parts that were changed, and of the person's. */
  kept: AgentSessionChange
  failed: boolean
  last?: Promise<unknown>
}

/**
 * A function that sends a chat's change after those before it. It answers the error of this change, and once no other
 * waits and one was not kept, what the runtime has.
 */
export function agentChatWriter() {
  const chats = new Map<number, ChatWrites>()
  return async (session: AgentSession, change: AgentSessionChange): Promise<{ error?: any; kept?: AgentSessionChange }> => {
    const { own_title = '', pinned = false } = session
    const chat: ChatWrites = chats.get(session.id) ?? { kept: { own_title, pinned }, failed: false }
    chats.set(session.id, chat)
    const send = async (before: ChatWrites['last']) => {
      await before
      try {
        await updateAgentSession(session.id, change)
        Object.assign(chat.kept, change)
        return undefined
      } catch (error) {
        chat.failed = true
        return error
      }
    }
    const write = send(chat.last)
    chat.last = write
    const error = await write
    if (chat.last !== write) return { error }
    chats.delete(session.id)
    return chat.failed ? { error, kept: chat.kept } : { error }
  }
}
