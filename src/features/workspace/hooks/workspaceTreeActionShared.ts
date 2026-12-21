import type { WorkspaceDocument } from '@/services/desktop'

/**
 * Shows a document read from disk in the editor (a Markdown one opens or reuses its session);
 * `by: 'person'` for a document the person just made (it counts for Getting Started).
 */
/**
 * Shows `document` in its tab. `root` is the workspace the document was read from, when the caller
 * knows it (a list that switched the workspace); the workspace open now otherwise.
 */
export type ApplyWorkspaceDocument = (document: WorkspaceDocument, options?: { by?: 'person'; root?: string }) => void | Promise<void>
