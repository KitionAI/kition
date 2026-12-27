/**
 * Deleting a chat of one workspace, named by its root: the runtime's delete, then what this computer kept of the chat
 * in that workspace (its draft, its replaced turns, its sources, its documents, and what an earlier version kept).
 * Nothing here touches a window's state, so a delete that runs after its workspace was left (a switch, the window
 * closing) cannot reach the workspace shown now.
 */
import { deleteAgentSession } from '@/api/agent'
import { forgetEarlierChat } from './agentChatCarryOver'
import { keptAgentChatHistories } from './agentChatHistory'
import { isEarlierChat } from './agentChatStorage'
import { keptAgentDrafts } from './agentComposerStore'
import { keptAgentDocumentContexts } from './agentDocumentContexts'
import { keptAgentLocalSources } from './agentLocalSources'

/** Forgets what this computer kept of a deleted chat of the workspace `rootPath`. */
export function forgetAgentChat(rootPath: string, sessionId: number) {
  for (const kept of [keptAgentDrafts, keptAgentChatHistories, keptAgentLocalSources, keptAgentDocumentContexts]) {
    kept.write(sessionId, undefined)
  }
  if (isEarlierChat(sessionId)) forgetEarlierChat(rootPath, sessionId)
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
