import type { AgentMentionableDocument } from './documentMentions'

/** Pasted text longer than this becomes a "Pasted text" chip instead of filling the composer. */
export const AGENT_PASTED_TEXT_LIMIT = 2000

/** A long text pasted into the composer, sent after the typed message. */
export type AgentPastedText = {
  id: string
  text: string
}

let nextPastedTextId = 0

export function agentPastedText(text: string): AgentPastedText {
  nextPastedTextId += 1
  return { id: `pasted-${nextPastedTextId}`, text }
}

/** The message a send carries: what was typed, then each pasted text. */
export function composeAgentMessage(draft: string, pasted: readonly AgentPastedText[] = []) {
  return [draft.trim(), ...pasted.map((item) => item.text.trim())].filter(Boolean).join('\n\n')
}

/** The @ menu's groups, in the order it lists them. */
export type AgentMentionGroup = 'current' | 'open' | 'recent' | 'workspace'

const GROUP_ORDER: readonly AgentMentionGroup[] = ['current', 'open', 'recent', 'workspace']

/**
 * The @ menu's documents under their headings: the document in front (Current selection), the
 * other open documents, the ones referenced lately, then the rest of the workspace. Within a group
 * the search's order stays.
 */
export function groupAgentMentions(input: {
  documents: readonly AgentMentionableDocument[]
  currentPath: string
  openPaths: ReadonlySet<string>
  recentPaths: ReadonlySet<string>
}): { document: AgentMentionableDocument; group: AgentMentionGroup }[] {
  const groupOf = (path: string): AgentMentionGroup => {
    if (input.currentPath && path === input.currentPath) return 'current'
    if (input.openPaths.has(path)) return 'open'
    if (input.recentPaths.has(path)) return 'recent'
    return 'workspace'
  }
  return input.documents
    .map((document, index) => ({ document, group: groupOf(document.path), index }))
    .sort((left, right) => (
      GROUP_ORDER.indexOf(left.group) - GROUP_ORDER.indexOf(right.group) || left.index - right.index
    ))
    .map(({ document, group }) => ({ document, group }))
}
