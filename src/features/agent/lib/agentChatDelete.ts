/**
 * Deleting a chat of one workspace, named by its root: the runtime's delete, then what this computer kept of the chat
 * in that workspace (its draft, its replaced turns, its sources, its documents, its title and pin). Nothing here
 * touches a window's state, so a delete that runs after its workspace was left (a switch, the window closing) cannot
 * reach the workspace shown now.
 */
import { deleteAgentSession } from '@/api/agent'
import { writeAgentChatHistoryForSession } from './agentChatHistory'
import { writeAgentChatIndexEntry } from './agentChatIndex'
import { writeAgentDraftForSession } from './agentComposerStore'
import { writeAgentDocumentContextsForSession } from './agentDocumentContexts'
import { writeAgentLocalSourcesForSession } from './agentLocalSources'

/**
 * Forgets what this computer kept of a deleted chat of the workspace `rootPath`. Each part is forgotten on its own: a
 * store that fails (full, or not there) leaves only its own part behind, and the delete goes on.
 */
export function forgetAgentChat(rootPath: string, sessionId: number) {
  const parts = [
    () => writeAgentDraftForSession(rootPath, sessionId, ''),
    () => writeAgentChatHistoryForSession(rootPath, sessionId, undefined),
    () => writeAgentLocalSourcesForSession(rootPath, sessionId, []),
    () => writeAgentDocumentContextsForSession(rootPath, sessionId, undefined),
    () => writeAgentChatIndexEntry(rootPath, sessionId, undefined),
  ]
  for (const forget of parts) {
    try {
      forget()
    } catch (error) {
      console.warn('[agent] could not forget part of a deleted chat', error)
    }
  }
}

/** Deletes a chat of the workspace `rootPath` in the runtime and forgets it here; false when the runtime refused. */
export async function deleteAgentChatOfWorkspace(rootPath: string, sessionId: number) {
  try {
    await deleteAgentSession(sessionId)
  } catch {
    return false
  }
  forgetAgentChat(rootPath, sessionId)
  return true
}
