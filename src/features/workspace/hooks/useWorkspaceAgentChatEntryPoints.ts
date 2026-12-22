import { useCallback, useEffect, useRef } from 'react'

import { askAiChoiceAgain, type useWorkspaceAgent } from '@/features/agent/public'
import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'

type WorkspaceAgent = ReturnType<typeof useWorkspaceAgent>

type UseWorkspaceAgentChatEntryPointsOptions = {
  openPanel: () => void
  activeSessionId: number | null
  setActiveSessionId: (sessionId: number | null) => void
  /** The panel's one way to start a chat (`useWorkspaceAgentPanel`'s `startChat`): one at a time. */
  startChat: (options?: { focusTab?: boolean }) => ReturnType<WorkspaceAgent['createNewAgentChat']>
  agentDrafts: WorkspaceAgent['agentDrafts']
  addAgentDocumentContext: WorkspaceAgent['addAgentDocumentContext']
  openDocument: (path: string) => Promise<void>
  /** Getting Started's welcome note, when the workspace has it. */
  welcomeGuidePath?: string
}

function focusComposer(deferred = false) {
  const dispatch = () => window.dispatchEvent(new CustomEvent('kition:agent:focus-composer'))
  if (deferred) window.requestAnimationFrame(dispatch)
  else dispatch()
}

/**
 * Every way a chat gets started from somewhere else in the workspace: Getting Started reopened from
 * Help & feedback, and a tree node added as context.
 * They share one rule: open the panel, reuse the active session unless it
 * is busy, drafted, or a fresh chat was asked for, then seed the composer.
 */
export function useWorkspaceAgentChatEntryPoints({
  openPanel,
  activeSessionId,
  setActiveSessionId,
  startChat,
  agentDrafts,
  addAgentDocumentContext,
  openDocument,
  welcomeGuidePath = '',
}: UseWorkspaceAgentChatEntryPointsOptions) {
  // Latest values for event listeners that must not re-subscribe on every render.
  const latestRef = useRef({ activeSessionId, agentDrafts })
  latestRef.current = { activeSessionId, agentDrafts }

  /** Returns the session to use, creating one when required or when none is active. */
  const ensureSession = useCallback(async (options: { forceNew?: boolean } = {}) => {
    openPanel()
    let sessionId = options.forceNew ? null : latestRef.current.activeSessionId
    if (!sessionId) {
      const session = await startChat({ focusTab: true })
      sessionId = session?.id ?? null
      if (sessionId) setActiveSessionId(sessionId)
    }
    return sessionId
  }, [openPanel, setActiveSessionId, startChat])

  const attachNodeMention = useCallback(async (node: WorkspaceTreeNode, { forceNew }: { forceNew: boolean }) => {
    const sessionId = await ensureSession({ forceNew })
    if (!sessionId) return
    // Added on purpose, also to a chat that was already being started when the node was added.
    addAgentDocumentContext(sessionId, node.path)
    focusComposer()
  }, [addAgentDocumentContext, ensureSession])

  const addNodeToChat = useCallback((node: WorkspaceTreeNode) => attachNodeMention(node, { forceNew: false }), [attachNodeMention])
  const addNodeToNewChat = useCallback((node: WorkspaceTreeNode) => attachNodeMention(node, { forceNew: true }), [attachNodeMention])

  // Getting Started reopened: the welcome note, and a new chat that asks how to use AI again.
  useEffect(() => {
    function reopenGettingStarted() {
      askAiChoiceAgain()
      void (async () => {
        // The welcome note is open, so it joins the chat by itself while it stays the active tab.
        if (welcomeGuidePath) await openDocument(welcomeGuidePath)
        await ensureSession({ forceNew: true })
      })()
    }
    window.addEventListener('kition:onboarding:open', reopenGettingStarted)
    return () => window.removeEventListener('kition:onboarding:open', reopenGettingStarted)
  }, [ensureSession, openDocument, welcomeGuidePath])

  return { addNodeToChat, addNodeToNewChat }
}
