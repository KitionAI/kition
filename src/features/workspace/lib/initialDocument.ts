/**
 * Which document opens after the workspace list loads. Pure so the
 * preference order is testable apart from the loader's side effects.
 */
import { inferWorkspaceItemFormat, isEditableWorkspaceFormat } from '@/features/workspace/lib/workspace'
import type { WorkspaceDocumentFormat } from '@/services/desktop'

type ListedItem = { path: string; format?: WorkspaceDocumentFormat }

/**
 * The caller's explicit path opens when it is an editable document still in the list. A listed
 * file that is not one (a kit file, an image) opens nothing in its place: the action was about
 * that file, so no other document stands in for it.
 *
 * Only when the workspace opens (`restore`, the default) does a document take the empty place:
 * the document already open, the last active document from a previous session, then Home.md,
 * then the first editable file. A refresh inside the open workspace (`restore: false`) opens
 * nothing else: with every tab closed, a sidebar action must not bring back a document whose
 * tab the person closed. A candidate only counts when it is still in the list. Returns '' when
 * nothing opens.
 */
export function resolveInitialDocumentPath(items: readonly ListedItem[], candidates: {
  preferredPath?: string
  activeDocumentPath?: string
  lastActivePath?: string
  restore?: boolean
}): string {
  const editable = items.filter((item) => isEditableWorkspaceFormat(item.format || inferWorkspaceItemFormat(item.path)))
  const has = (path: string | undefined) => Boolean(path) && editable.some((item) => item.path === path)
  const { preferredPath, restore = true } = candidates
  if (has(preferredPath)) return preferredPath as string
  if (preferredPath && items.some((item) => item.path === preferredPath)) return ''
  if (!restore) return ''
  const home = editable.find((item) => item.path === 'Home.md')?.path
  for (const candidate of [candidates.activeDocumentPath, candidates.lastActivePath, home]) {
    if (has(candidate)) return candidate as string
  }
  return editable[0]?.path || ''
}
