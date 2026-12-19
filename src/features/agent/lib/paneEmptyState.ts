// What AI Chat offers before the first message: a title, one line on what the agent can do, and
// three starters. The starters follow what the person is looking at: the open document's kit (three
// per kit, kept in agent.json's `emptyState.kits.<kit name>`), a gallery, a document no kit opens,
// or the workspace when no document is open. A text document's size adds one starter where it is
// cheap to know: an empty one starts from an outline, a long one is summarized.
//
// Every string lives in agent.json's `emptyState` namespace; this module only picks the keys, so the
// choice can be unit-tested without rendering the panel.

import type { AgentPaneContext } from '@/api/agent'

export type { AgentPaneContext }

/** A starter card: what fills the composer, and what it will change. */
export type AgentEmptyStarter = {
  /** The starter's key in its set; `outline` and `summarize` for the document-state starters. */
  key: string
  /** The starter's text, and the message it puts in the composer. */
  label: string
  /** One line on what it will change. */
  change: string
  prompt: string
  /** The kit whose icon the card shows; none for a starter with an action icon. */
  kit?: string
}

export type AgentEmptyStateConfig = { description: string; suggestions: AgentEmptyStarter[] }

type Translate = (key: string, opts?: Record<string, unknown>) => string

/** How many starters the empty state shows. */
export const STARTER_COUNT = 3

/**
 * The starters of each pane that are not a kit's: a gallery's, and a document's that no kit of
 * this build opens. Each key has `emptyState.<pane>.suggestions.<key>.{label,change}` in agent.json.
 */
export const PANE_SUGGESTIONS: Record<AgentPaneContext, readonly string[]> = {
  document: ['summarize', 'proofread', 'checklist'],
  gallery: ['describeEach', 'groupByTopic', 'pickHero'],
}

/** The starters with no document open: `emptyState.workspace.suggestions.<key>`. */
export const WORKSPACE_SUGGESTIONS: readonly string[] = ['overview', 'newNote', 'find']

/** A text document at most this long has nothing in it yet but perhaps a title. */
export const EMPTY_DOCUMENT_BYTES = 64
/** A text document at least this long (about 1,500 words) is worth a summary. */
export const LONG_DOCUMENT_BYTES = 10_000

function starter(namespace: string, key: string, t: Translate, kit?: string): AgentEmptyStarter {
  const label = t(`${namespace}.${key}.label`)
  return { key, label, change: t(`${namespace}.${key}.change`), prompt: label, ...(kit ? { kit } : {}) }
}

/** The empty state of a pane with no kit's starters: a gallery, or a document no kit opens. */
export function emptyStateForPane(pane: AgentPaneContext, t: Translate): AgentEmptyStateConfig {
  const suggestionKeys = PANE_SUGGESTIONS[pane] || PANE_SUGGESTIONS.document
  return {
    description: t(`emptyState.${pane}.description`),
    suggestions: suggestionKeys.map((key) => starter(`emptyState.${pane}.suggestions`, key, t)),
  }
}

/** The open document, as far as the empty state needs it. */
export type AgentEmptyDocument = {
  /** The name of the kit that opens it; none when no kit of this build does. */
  kit?: string
  /** The keys of that kit's starters in agent.json (`emptyState.kits.<kit>`); empty when it has none. */
  kitStarterKeys?: readonly string[]
  /** Its size in bytes, when the workspace listing has it. */
  size?: number
  /** It is text, so its size says how much is in it. */
  text: boolean
}

/** The document-state starter: an empty text document gets an outline, a long one a summary. */
function documentStateStarter(document: AgentEmptyDocument, t: Translate): AgentEmptyStarter | null {
  if (!document.text || document.size === undefined) return null
  if (document.size <= EMPTY_DOCUMENT_BYTES) return starter('emptyState.state', 'outline', t)
  if (document.size >= LONG_DOCUMENT_BYTES) return starter('emptyState.state', 'summarize', t)
  return null
}

/**
 * The empty state for what the person is looking at: the gallery's starters, the workspace's with
 * no document open, else the document's kit's (or the generic document starters when no kit has
 * any), with the document-state starter first when there is one.
 */
export function agentEmptyState(
  { pane, document }: { pane: AgentPaneContext; document: AgentEmptyDocument | null },
  t: Translate,
): AgentEmptyStateConfig {
  if (pane === 'gallery') return emptyStateForPane('gallery', t)
  if (!document) {
    return {
      description: t('emptyState.workspace.description'),
      suggestions: WORKSPACE_SUGGESTIONS.map((key) => starter('emptyState.workspace.suggestions', key, t)),
    }
  }
  const kitKeys = document.kit ? document.kitStarterKeys ?? [] : []
  const base = document.kit && kitKeys.length
    ? kitKeys.map((key) => starter(`emptyState.kits.${document.kit}`, key, t, document.kit))
    : emptyStateForPane('document', t).suggestions
  const state = documentStateStarter(document, t)
  const suggestions = state ? [state, ...base.filter((each) => each.label !== state.label)] : base
  return { description: t('emptyState.document.description'), suggestions: suggestions.slice(0, STARTER_COUNT) }
}
