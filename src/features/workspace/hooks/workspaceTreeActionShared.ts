import type { WorkspaceDocument } from '@/services/desktop'

/**
 * Shows a document read from disk in the editor (a Markdown one opens or reuses its session);
 * `by: 'person'` for a document the person just made (it counts for Getting Started).
 */
export type ApplyWorkspaceDocument = (document: WorkspaceDocument, options?: { by?: 'person' }) => void | Promise<void>
