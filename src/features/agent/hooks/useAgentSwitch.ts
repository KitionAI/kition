import { useCallback, useRef } from 'react'
import type { AgentId } from '@/api/agent'
import { isTerminalAgent } from '@/features/agent/lib/agentDefault'
import type { useAgentChats } from './useAgentChats'
import type { useAgentComposerDrafts } from './useAgentComposerDrafts'
import type { useAgentDocumentContexts } from './useAgentDocumentContexts'
import type { useAgentReceipts } from './useAgentReceipts'
import type { useAgentSending } from './useAgentSending'
import type { AgentWorkspace } from './useAgentWorkspace'

/** A switch of agent: a new chat with the other agent takes what the old one's composer holds. */
export function useAgentSwitch({ workspace, chats, receipts, documents, composer, sending, deleteAgentChat }: {
  workspace: AgentWorkspace
  chats: ReturnType<typeof useAgentChats>
  receipts: ReturnType<typeof useAgentReceipts>
  documents: ReturnType<typeof useAgentDocumentContexts>
  composer: ReturnType<typeof useAgentComposerDrafts>
  sending: ReturnType<typeof useAgentSending>
  deleteAgentChat: (sessionId: number, unused: true) => Promise<boolean>
}) {
  const { agents, createNewAgentChat, chatHistoryOf, isAgentLocked, rememberDefaultAgent } = chats
  const { logReadOf, syncSessionEvents, isLogEmpty } = receipts
  const { holdsDocuments, moveDocumentContexts } = documents
  const { holdsDraft, moveComposerDraft } = composer
  const { isSendInFlight } = sending

  const isAgentLockedRef = useRef(isAgentLocked)
  isAgentLockedRef.current = isAgentLocked

  /**
   * Whether a chat is unused, read as it is now: its log read to the end without a failure and holding no turn,
   * nothing running in it, and no conversation branched into it. A chat whose log is still loading is not.
   */
  const isUnusedChat = useCallback((sessionId: number) => (
    isLogEmpty(sessionId)
      && !isSendInFlight(sessionId)
      && !chatHistoryOf(sessionId)?.branch
      && !isAgentLockedRef.current(sessionId)
  ), [chatHistoryOf, isLogEmpty, isSendInFlight])

  /** Whether a chat's composer holds something: a typed message, a pasted text, a local source or an attached document. */
  const composerHolds = useCallback((sessionId: number) => (
    holdsDraft(sessionId) || holdsDocuments(sessionId)
  ), [holdsDocuments, holdsDraft])

  /**
   * Starts a conversation with another agent and makes it the default for new ones. An external agent keeps its
   * context in its own process, so a conversation never changes agent.
   *
   * Once the new chat exists, what the old chat's composer holds then and its documents go to it. An agent in a
   * terminal takes no composer, so a chat whose composer holds something stays as it is, in the history. The old
   * chat's log is then read to its end again (after any read under way: another window may have added a turn since),
   * and the chat is taken away only when that read found it unused (`isUnusedChat`) and the runtime does too: nobody
   * asked for a chat to be deleted. A workspace left meanwhile ends the switch where it is.
   */
  const switchAgent = useCallback(async (sessionId: number | null, agent: AgentId) => {
    if (sessionId !== null && isAgentLocked(sessionId)) return
    const generation = workspace.generation
    const left = () => workspace.generation !== generation
    rememberDefaultAgent(agent)
    const created = await createNewAgentChat({ focusTab: true, agent })
    if (!created || sessionId === null || left()) return
    if (isTerminalAgent(agent, agents) && composerHolds(sessionId)) return
    moveComposerDraft(sessionId, created.id)
    moveDocumentContexts(sessionId, created.id)
    await logReadOf(sessionId)?.catch(() => undefined)
    if (left()) return
    await syncSessionEvents(sessionId).catch(() => undefined)
    // An unused conversation would only clutter the history.
    if (!left() && isUnusedChat(sessionId)) await deleteAgentChat(sessionId, true)
  }, [
    agents, composerHolds, createNewAgentChat, deleteAgentChat, isAgentLocked, isUnusedChat, logReadOf, moveComposerDraft,
    moveDocumentContexts, rememberDefaultAgent, syncSessionEvents, workspace,
  ])


  return { switchAgent }
}
