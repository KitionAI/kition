import { useCallback, useMemo, useRef, useState } from 'react'
import type { AgentLocalSource, AgentPaneContext, AgentTaskMode } from '@/api/agent'
import {
  buildAgentDocumentMentionPromptContext,
  buildExternalAgentPromptContext,
  extractAgentDocumentMentionTokens,
  flattenMentionableWorkspaceDocuments,
  isBinaryAttachmentMention,
  resolveAgentMentionDocumentPath,
  resolveAgentTurnDocuments,
  type AgentMentionableDocument,
} from '@/features/agent/lib/documentMentions'
import { resolveAgentDocumentTarget } from '@/features/agent/lib/agentDocumentTargeting'
import {
  agentDocumentContextOf,
  attachAgentDocumentContext,
  detachAgentDocumentContext,
  isAgentDocumentDismissed,
  readAgentDocumentContextsForWorkspace,
  releaseClosedAgentDocumentDismissals,
  resolveAgentDocumentContextPath,
  resolveAgentDocumentContextPaths,
  writeAgentDocumentContextsForSession,
  type AgentDocumentContext,
} from '@/features/agent/lib/agentDocumentContexts'
import {
  readAgentLocalSourcesForWorkspace,
  writeAgentLocalSourcesForSession,
} from '@/features/agent/lib/agentLocalSources'
import { buildAgentDocumentEditingPromptContext } from '@/features/agent/lib/agentDocumentEditing'
import { withoutSession } from '@/features/agent/lib/agentSessionRecords'
import { inferWorkspaceItemFormat } from '@/services/workspaceFormats'
import {
  listWorkspaceDocuments,
  type WorkspaceDocumentFormat,
  type WorkspaceDocumentTreeItem,
} from '@/services/desktop'
import type { AgentWorkspace } from './useAgentWorkspace'

/** What the workspace tells a turn about the open tab. */
type WorkspaceAgentTurnContext = {
  activeDocumentPath?: string
  activeDocumentFormat?: WorkspaceDocumentFormat
  taskMode?: AgentTaskMode
  /** Active workbench tab type. Forwarded to streamAgentMessage so the
   *  backend can swap pane-specific instructions in the system prompt
   *  (e.g. don't suggest document_write when the pane is an image
   *  gallery). Defaults to "document" upstream when omitted. */
  paneContext?: AgentPaneContext
}

export type GetAgentTurnContext = () =>
  | WorkspaceAgentTurnContext
  | null
  | undefined
  | Promise<WorkspaceAgentTurnContext | null | undefined>

/**
 * What a turn is about, taken once: when Send is pressed, a message is queued, or before the folder picker
 * opens. `activeDocumentPath` is the open document then; `documentContextPaths` are the chat's documents then.
 */
export type AgentTurnSnapshot = {
  context: WorkspaceAgentTurnContext | undefined
  activeDocumentPath: string
  documentContextPaths: string[]
}

type AgentTurnDocumentsInput = {
  content: string
  external: boolean
  turn: AgentTurnSnapshot
}

/**
 * What a turn of `content` tells the agent about its documents: the active one, the ones
 * referenced with @ or attached to the chat, which go with it as files, and where a Markdown
 * answer is saved. An agent on this computer gets Kition's rules with its session; each turn
 * says which documents and which of Kition's tools.
 */
function agentTurnDocuments(
  { content, external, turn }: AgentTurnDocumentsInput,
  availableMentionableDocuments: AgentMentionableDocument[],
) {
  const { activeDocumentPath: automaticActiveDocumentPath, documentContextPaths } = turn
  const documentsByPath = new Map(
    availableMentionableDocuments.map((document) => [document.path, document]),
  )
  const activeDocumentPath = documentContextPaths.find((path) => (
    path === automaticActiveDocumentPath || documentsByPath.get(path)?.kind !== 'folder'
  )) || ''
  const contextReferencePaths = documentContextPaths.filter(
    (path) => path !== activeDocumentPath,
  )
  const activeDocumentFormat = activeDocumentPath === automaticActiveDocumentPath
    ? turn.context?.activeDocumentFormat
    : documentsByPath.get(activeDocumentPath)?.format
  // The chat's documents by their exact paths; only what the message mentions is matched as typed.
  const mentionResolution = resolveAgentTurnDocuments({
    content,
    paths: contextReferencePaths,
    documents: availableMentionableDocuments,
  })
  const promptContext = external ? buildExternalAgentPromptContext({
    activeDocumentPath,
    activeDocumentFormat,
    referencedDocuments: mentionResolution.resolved,
    unresolvedTokens: mentionResolution.unresolved,
  }) : [
    buildAgentDocumentMentionPromptContext({
      activeDocumentPath,
      activeDocumentFormat,
      referencedDocuments: mentionResolution.resolved,
      unresolvedTokens: mentionResolution.unresolved,
    }),
    buildAgentDocumentEditingPromptContext({
      activeDocumentPath,
      activeDocumentFormat,
    }),
  ].filter(Boolean).join('\n\n')
  const attachmentPaths = Array.from(new Set([
    ...(isBinaryAttachmentMention(activeDocumentFormat, activeDocumentPath)
      ? [activeDocumentPath]
      : []),
    ...mentionResolution.resolved
      .filter(
        (document) => document.kind !== 'folder'
          && isBinaryAttachmentMention(document.format, document.path),
      )
      .map((document) => document.path),
  // An agent on this computer reads documents through Kition's tools; only images go with it.
  ].filter((path) => !external || inferWorkspaceItemFormat(path) === 'image')))
  const { requestActiveDocumentPath, saveMarkdown } = resolveAgentDocumentTarget({
    currentDocumentPath: activeDocumentPath,
    referencedDocuments: mentionResolution.resolved,
    bindDocumentContext: Boolean(activeDocumentPath),
    allowSaveMarkdown: true,
  })
  return { promptContext, attachmentPaths, requestActiveDocumentPath, saveMarkdown }
}


/**
 * The documents each chat works on: the open one (unless the person took it out of the chat), the ones attached
 * on purpose, the local folders it reads, the workspace's documents the @ menu offers, and what a turn tells the
 * agent about them. All of a chat's document context lives here.
 */
export function useAgentDocumentContexts({ workspace, rootPath, workspaceTreeItems, getTurnContext }: {
  workspace: AgentWorkspace
  rootPath: string
  workspaceTreeItems?: WorkspaceDocumentTreeItem[]
  getTurnContext?: GetAgentTurnContext
}) {
  const [fallbackMentionableDocuments, setFallbackMentionableDocuments] = useState<AgentMentionableDocument[]>([])
  const liveMentionableDocuments = useMemo(
    () => workspaceTreeItems === undefined
      ? []
      : flattenMentionableWorkspaceDocuments(workspaceTreeItems),
    [workspaceTreeItems],
  )
  const mentionableDocuments = workspaceTreeItems === undefined
    ? fallbackMentionableDocuments
    : liveMentionableDocuments
  // The workspace's documents now, so a chat's documents compare their paths as the composer resolves them.
  const mentionableDocumentsRef = useRef(mentionableDocuments)
  mentionableDocumentsRef.current = mentionableDocuments
  const [agentLocalSources, setAgentLocalSources] = useState<Record<number, AgentLocalSource[]>>({})
  // The local folders as last rendered: a switch of agent reads them once its new chat exists.
  const agentLocalSourcesRef = useRef(agentLocalSources)
  agentLocalSourcesRef.current = agentLocalSources
  const [agentDocumentContexts, setAgentDocumentContexts] = useState<Record<number, AgentDocumentContext>>({})
  const agentDocumentContextsRef = useRef<Record<number, AgentDocumentContext>>({})
  // The document open in the editor, as `followAgentOpenDocument` last heard it; undefined until then.
  const openDocumentPathRef = useRef<string | undefined>(undefined)

  const storeAgentDocumentContext = useCallback((sessionId: number, context: AgentDocumentContext) => {
    const next = { ...agentDocumentContextsRef.current, [sessionId]: context }
    agentDocumentContextsRef.current = next
    setAgentDocumentContexts(next)
    writeAgentDocumentContextsForSession(rootPath, sessionId, context)
  }, [rootPath])

  /** Adds a document to the chat on purpose: it stays whatever document is open. */
  const addAgentDocumentContext = useCallback((sessionId: number, path: string) => {
    const normalizedPath = String(path || '').trim()
    if (!normalizedPath) return
    storeAgentDocumentContext(sessionId, attachAgentDocumentContext(
      agentDocumentContextsRef.current[sessionId],
      normalizedPath,
      mentionableDocumentsRef.current,
    ))
  }, [storeAgentDocumentContext])

  /**
   * Takes a document out of the chat. `activePath` is the document open in the editor: taken out, it does not
   * come back by itself while it is open (when it is not given, `path` is taken to be the open document).
   */
  const removeAgentDocumentContext = useCallback((sessionId: number, path: string, activePath?: string) => {
    const normalizedPath = String(path || '').trim()
    if (!normalizedPath) return
    storeAgentDocumentContext(sessionId, detachAgentDocumentContext(
      agentDocumentContextsRef.current[sessionId],
      normalizedPath,
      activePath,
      mentionableDocumentsRef.current,
    ))
  }, [storeAgentDocumentContext])

  /**
   * The document open in the editor is now `activePath`: a document taken out of a chat while it was open
   * stays out only while it is open, so reopening it brings it back to the chat.
   */
  const followAgentOpenDocument = useCallback((activePath: string) => {
    openDocumentPathRef.current = activePath
    for (const [sessionId, context] of Object.entries(agentDocumentContextsRef.current)) {
      const next = releaseClosedAgentDocumentDismissals(context, activePath, mentionableDocumentsRef.current)
      if (next !== context) storeAgentDocumentContext(Number(sessionId), next)
    }
  }, [storeAgentDocumentContext])

  /**
   * What a new chat starts with: documents it is about on purpose (`documentPaths`), or the documents of the chat
   * it branches from as they are now (`documentContext`: a dismissal ends when its document is no longer open).
   */
  const initialDocumentContext = useCallback((options?: {
    documentPaths?: string[]
    documentContext?: AgentDocumentContext
  }): AgentDocumentContext => (
    options?.documentContext && openDocumentPathRef.current !== undefined
      ? releaseClosedAgentDocumentDismissals(
        options.documentContext,
        openDocumentPathRef.current,
        mentionableDocumentsRef.current,
      )
      : options?.documentContext ?? agentDocumentContextOf(options?.documentPaths)
  ), [])

  /** A new chat starts with these documents (`initialDocumentContext`). */
  const startDocumentContexts = useCallback((sessionId: number, context: AgentDocumentContext) => {
    if (context.attached.length || context.dismissed.length) storeAgentDocumentContext(sessionId, context)
  }, [storeAgentDocumentContext])

  /** The chat's documents: those attached and those taken out; `undefined` while it only follows the open document. */
  const documentContextsOf = useCallback((sessionId: number): AgentDocumentContext | undefined => (
    agentDocumentContextsRef.current[sessionId]
  ), [])

  /** Whether the person took the open document (`activePath`) out of this chat. */
  const isOpenDocumentDismissed = useCallback((sessionId: number, activePath: string) => isAgentDocumentDismissed(
    agentDocumentContextsRef.current,
    sessionId,
    activePath,
    mentionableDocumentsRef.current,
  ), [])

  const resolveAgentDocumentContext = useCallback((sessionId: number, automaticPath: string) => (
    resolveAgentDocumentContextPath(agentDocumentContexts, sessionId, automaticPath, mentionableDocuments)
  ), [agentDocumentContexts, mentionableDocuments])

  const resolveAgentDocumentContexts = useCallback((sessionId: number, automaticPath: string) => (
    resolveAgentDocumentContextPaths(agentDocumentContexts, sessionId, automaticPath, mentionableDocuments)
  ), [agentDocumentContexts, mentionableDocuments])

  /** What a turn of `sessionId` is about now: the open document and the chat's documents. */
  const takeAgentTurn = useCallback(async (sessionId: number): Promise<AgentTurnSnapshot> => {
    const context = (await getTurnContext?.()) || undefined
    const activeDocumentPath = resolveAgentMentionDocumentPath(
      mentionableDocumentsRef.current,
      String(context?.activeDocumentPath || ''),
    )
    const documentContextPaths = resolveAgentDocumentContextPaths(
      agentDocumentContextsRef.current,
      sessionId,
      activeDocumentPath,
      mentionableDocumentsRef.current,
    )
    return { context, activeDocumentPath, documentContextPaths }
  }, [getTurnContext])

  const addAgentLocalSource = useCallback((sessionId: number, source: AgentLocalSource) => {
    setAgentLocalSources((current) => {
      const existing = current[sessionId] || []
      if (existing.some((item) => item.root_path === source.root_path)) {
        return current
      }
      const nextSources = [...existing, source].slice(0, 8)
      writeAgentLocalSourcesForSession(rootPath, sessionId, nextSources)
      return { ...current, [sessionId]: nextSources }
    })
  }, [rootPath])

  const removeAgentLocalSource = useCallback((sessionId: number, sourceId: string) => {
    setAgentLocalSources((current) => {
      const nextSources = (current[sessionId] || []).filter((item) => item.id !== sourceId)
      if (nextSources.length === (current[sessionId] || []).length) {
        return current
      }
      writeAgentLocalSourcesForSession(rootPath, sessionId, nextSources)
      return nextSources.length ? { ...current, [sessionId]: nextSources } : withoutSession(current, sessionId)
    })
  }, [rootPath])

  const refreshMentionableDocuments = useCallback(async () => {
    try {
      const response = await listWorkspaceDocuments()
      setFallbackMentionableDocuments(flattenMentionableWorkspaceDocuments(response.items || []))
    } catch {
      setFallbackMentionableDocuments([])
    }
  }, [])

  /**
   * What a turn of `content` tells the agent about its documents (`agentTurnDocuments`); `null` when the send
   * ended (`ended`) while the workspace's documents were listed.
   */
  const turnDocuments = useCallback(async (input: AgentTurnDocumentsInput, ended: () => boolean) => {
    const mentionTokens = new Set([...extractAgentDocumentMentionTokens(input.content), ...input.turn.documentContextPaths])
    let availableMentionableDocuments = mentionableDocuments
    if (mentionTokens.size && !availableMentionableDocuments.length) {
      try {
        const response = await listWorkspaceDocuments()
        availableMentionableDocuments = flattenMentionableWorkspaceDocuments(response.items || [])
        setFallbackMentionableDocuments(availableMentionableDocuments)
      } catch {
        availableMentionableDocuments = []
      }
      if (ended()) return null
    }
    return agentTurnDocuments(input, availableMentionableDocuments)
  }, [mentionableDocuments])

  /** Another workspace: its chats' documents and folders, as this computer kept them. */
  const resetDocumentContexts = useCallback((root: string) => {
    setFallbackMentionableDocuments([])
    setAgentLocalSources(readAgentLocalSourcesForWorkspace(root))
    const nextDocumentContexts = readAgentDocumentContextsForWorkspace(root)
    agentDocumentContextsRef.current = nextDocumentContexts
    setAgentDocumentContexts(nextDocumentContexts)
  }, [])

  /** Whether a chat holds a local folder or a document attached on purpose, read as it is now. */
  const holdsDocuments = useCallback((sessionId: number) => Boolean(
    agentLocalSourcesRef.current[sessionId]?.length || agentDocumentContextsRef.current[sessionId]?.attached.length,
  ), [])

  /** A switch of agent: the chat's local folders as they are now go to another chat, which gets its documents too. */
  const moveDocumentContexts = useCallback((from: number, to: number) => {
    const sources = agentLocalSourcesRef.current[from] || []
    if (sources.length) {
      writeAgentLocalSourcesForSession(workspace.root, to, sources)
      writeAgentLocalSourcesForSession(workspace.root, from, [])
      setAgentLocalSources((current) => {
        const next = { ...current, [to]: sources }
        delete next[from]
        return next
      })
    }
    const documents = agentDocumentContextsRef.current[from]
    if (documents) storeAgentDocumentContext(to, documents)
  }, [storeAgentDocumentContext, workspace])

  /** A deleted chat: its documents and folders go from this window (`forgetAgentChat` forgets what was stored). */
  const forgetDocumentContexts = useCallback((sessionId: number) => {
    setAgentLocalSources((current) => withoutSession(current, sessionId))
    setAgentDocumentContexts((current) => {
      const next = withoutSession(current, sessionId)
      agentDocumentContextsRef.current = next
      return next
    })
  }, [])

  return {
    mentionableDocuments,
    agentLocalSources,
    agentDocumentContexts,
    addAgentDocumentContext,
    removeAgentDocumentContext,
    followAgentOpenDocument,
    initialDocumentContext,
    startDocumentContexts,
    documentContextsOf,
    isOpenDocumentDismissed,
    resolveAgentDocumentContext,
    resolveAgentDocumentContexts,
    takeAgentTurn,
    addAgentLocalSource,
    removeAgentLocalSource,
    refreshMentionableDocuments,
    turnDocuments,
    resetDocumentContexts,
    holdsDocuments,
    moveDocumentContexts,
    forgetDocumentContexts,
  }
}
