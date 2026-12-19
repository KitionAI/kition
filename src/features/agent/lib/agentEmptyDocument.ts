import { kitEditingExtension } from '@/lib/kitCatalog'
import { inferWorkspaceItemFormat } from '@/services/workspaceFormats'
import type { WorkspaceDocumentFormat } from '@/services/desktop'
import type { AgentMentionableDocument } from './documentMentions'
import type { AgentEmptyDocument } from './paneEmptyState'

/** Kition's own formats whose size says how much text is in them. */
const TEXT_FORMATS = new Set<WorkspaceDocumentFormat>(['markdown', 'text', 'html', 'csv', 'json'])

/**
 * The open document as AI Chat's empty state needs it: the kit that edits it (and that kit's
 * starters; a kit that only views the file cannot do what they offer), and its size from the
 * workspace listing when the listing has it.
 */
export function agentEmptyDocument(
  path: string,
  documents: readonly AgentMentionableDocument[],
  kitStarterKeys: (kit: string) => string[],
): AgentEmptyDocument {
  const format = inferWorkspaceItemFormat(path)
  const name = path.split(/[\\/]/).pop() ?? ''
  const dot = name.lastIndexOf('.')
  const kit = dot > 0 ? kitEditingExtension(name.slice(dot + 1).toLowerCase()) : undefined
  const size = documents.find((document) => document.kind === 'file' && document.path === path)?.size
  return {
    ...(kit ? { kit: kit.name, kitStarterKeys: kitStarterKeys(kit.name) } : {}),
    ...(size !== undefined ? { size } : {}),
    text: TEXT_FORMATS.has(format) || Boolean(kit?.text),
  }
}
