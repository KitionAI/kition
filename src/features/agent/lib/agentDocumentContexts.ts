import { resolveAgentMentionDocumentPath, type AgentMentionableDocument } from '@/features/agent/lib/documentMentions'
import { agentChatStorage } from './agentChatStorage'

/**
 * The documents one chat is about, apart from the document open in the editor.
 *
 * - `attached`: documents the person added to the chat on purpose (`+`, `@`, "Add to chat", a chat started
 *   from a file). They stay whatever tab is active.
 * - `dismissed`: documents the person took out of the chat while they were the open one. The open document
 *   joins the chat by itself unless it is dismissed here.
 *
 * The open document itself is never stored: it follows the active tab and goes away when no document is open.
 *
 * Paths are compared the way the composer resolves them (`resolveAgentMentionDocumentPath`): `docs\a.md`,
 * `./docs/a.md` and, given the workspace's documents, `Docs/A.md` name one document. The functions take those
 * documents as `documents`; without them only the spelling of the path is normalized.
 */
export type AgentDocumentContext = {
  attached: string[]
  dismissed: string[]
}

/** The documents each chat is about, apart from the open one. */
export const keptAgentDocumentContexts = agentChatStorage('kition.agent.document-contexts.v3', (value) => {
  const { attached, dismissed } = (value ?? {}) as Partial<Record<keyof AgentDocumentContext, unknown>>
  const context: AgentDocumentContext = {
    attached: normalizeAgentDocumentContextPaths(attached),
    dismissed: normalizeAgentDocumentContextPaths(dismissed),
  }
  return context.attached.length || context.dismissed.length ? context : undefined
})

const emptyContext: AgentDocumentContext = { attached: [], dismissed: [] }

/** The chat's documents: the open document first (unless dismissed), then the attached ones. */
export function resolveAgentDocumentContextPaths(
  contexts: Record<number, AgentDocumentContext>,
  sessionId: number,
  activePath: string,
  documents: AgentMentionableDocument[] = [],
) {
  const context = contexts[sessionId] ?? emptyContext
  const active = agentDocumentPath(activePath, documents)
  const automatic = active && !samePaths(context.dismissed, documents).has(active) ? [active] : []
  return normalizeAgentDocumentContextPaths([...automatic, ...context.attached], documents)
}

export function resolveAgentDocumentContextPath(
  contexts: Record<number, AgentDocumentContext>,
  sessionId: number,
  activePath: string,
  documents: AgentMentionableDocument[] = [],
) {
  return resolveAgentDocumentContextPaths(contexts, sessionId, activePath, documents)[0] || ''
}

/** Whether the person took the open document out of this chat. */
export function isAgentDocumentDismissed(
  contexts: Record<number, AgentDocumentContext>,
  sessionId: number,
  activePath: string,
  documents: AgentMentionableDocument[] = [],
) {
  const active = agentDocumentPath(activePath, documents)
  return Boolean(active) && samePaths(contexts[sessionId]?.dismissed ?? [], documents).has(active)
}

/** A context of documents added on purpose, for a new chat. */
export function agentDocumentContextOf(paths: unknown): AgentDocumentContext {
  return { attached: normalizeAgentDocumentContextPaths(paths), dismissed: [] }
}

/** Adds a document on purpose; one dismissed before comes back. */
export function attachAgentDocumentContext(
  context: AgentDocumentContext | undefined,
  path: string,
  documents: AgentMentionableDocument[] = [],
): AgentDocumentContext {
  const current = context ?? emptyContext
  const attached = agentDocumentPath(path, documents)
  return {
    attached: normalizeAgentDocumentContextPaths([...current.attached, attached], documents),
    dismissed: normalizeAgentDocumentContextPaths(current.dismissed, documents)
      .filter((candidate) => candidate !== attached),
  }
}

/**
 * Takes a document out of the chat. The open document is dismissed as well, so that it does not come back by
 * itself; `activePath` is the open document (when it is not given, the path is dismissed too).
 */
export function detachAgentDocumentContext(
  context: AgentDocumentContext | undefined,
  path: string,
  activePath?: string,
  documents: AgentMentionableDocument[] = [],
): AgentDocumentContext {
  const current = context ?? emptyContext
  const detached = agentDocumentPath(path, documents)
  const dismiss = activePath === undefined || agentDocumentPath(activePath, documents) === detached
  const dismissed = normalizeAgentDocumentContextPaths(current.dismissed, documents)
  return {
    attached: normalizeAgentDocumentContextPaths(current.attached, documents)
      .filter((candidate) => candidate !== detached),
    dismissed: dismiss ? normalizeAgentDocumentContextPaths([...dismissed, detached], documents) : dismissed,
  }
}

/**
 * Forgets the dismissals of documents that are not open any more: a document stays out of the chat only while
 * it is the open one, and comes back by itself when it is opened again. Returns `context` itself when nothing
 * changes.
 */
export function releaseClosedAgentDocumentDismissals(
  context: AgentDocumentContext,
  activePath: string,
  documents: AgentMentionableDocument[] = [],
): AgentDocumentContext {
  const active = agentDocumentPath(activePath, documents)
  const dismissed = context.dismissed.filter((path) => agentDocumentPath(path, documents) === active)
  return dismissed.length === context.dismissed.length ? context : { ...context, dismissed }
}

/** One document's path as the composer resolves it; empty for anything that is not a path. */
function agentDocumentPath(path: unknown, documents: AgentMentionableDocument[]) {
  return typeof path === 'string' ? resolveAgentMentionDocumentPath(documents, path) : ''
}

function samePaths(paths: string[], documents: AgentMentionableDocument[]) {
  return new Set(paths.map((path) => agentDocumentPath(path, documents)))
}

function normalizeAgentDocumentContextPaths(paths: unknown, documents: AgentMentionableDocument[] = []) {
  if (!Array.isArray(paths)) {
    return []
  }
  const result: string[] = []
  const seen = new Set<string>()
  for (const rawPath of paths) {
    // Stored lists come from localStorage: an item that is not a string is not a path.
    const path = agentDocumentPath(rawPath, documents)
    if (!path || seen.has(path)) {
      continue
    }
    seen.add(path)
    result.push(path)
  }
  return result
}
