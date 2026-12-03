import type { KitFileActions } from '@/features/kits/public'
import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'

/** The workspace's flows a kit's File menu reaches, the same ones the sidebar tree runs. */
export type DocumentFileFlows = {
  /** The tree's node of `path`, if the tree lists it. */
  node: (path: string) => WorkspaceTreeNode | undefined
  /** The sidebar's + menu: true once the person chose what to create. */
  newDocument: () => Promise<boolean>
  /** Asks for a new name (prefilled with `suggested`, else the node's title); null when cancelled. */
  askName: (node: WorkspaceTreeNode, suggested?: string) => Promise<string | null>
  /** The tree's rename: the node's new path, or null when nothing was renamed. */
  rename: (node: WorkspaceTreeNode, title: string) => Promise<string | null>
  /** Asks where to move the node (`target` null: the workspace root); null when cancelled. */
  askFolder: (node: WorkspaceTreeNode) => Promise<{ target: WorkspaceTreeNode | null } | null>
  /** The tree's Move to: true once moved. */
  move: (node: WorkspaceTreeNode, target: WorkspaceTreeNode | null) => Promise<boolean>
  /** The tree's Delete (it asks first): true once in the Trash and the tab closed. */
  remove: (node: WorkspaceTreeNode) => Promise<boolean>
  /** The tree's Show in Finder / Explorer; only where the desktop app reaches the file manager. */
  reveal?: (path: string) => Promise<unknown>
  /** Shows the version history of the document open at `path`: false when it has none to show. */
  history?: (path: string) => boolean
}

/**
 * What the kit editing `path` may ask the workspace for in its File menu, through the same flows
 * as the tree: each runs on the document's tree node as it is when asked (none: not done).
 */
export function documentFileActions(path: string, flows: DocumentFileFlows): KitFileActions {
  const node = () => {
    const found = flows.node(path)
    return found && !found.virtual ? found : null
  }
  return {
    newDocument: () => flows.newDocument(),
    rename: async (suggested) => {
      const current = node()
      const title = current ? await flows.askName(current, suggested) : null
      const moved = current && title ? await flows.rename(current, title) : null
      return moved ? (moved.split('/').pop() ?? moved) : null
    },
    move: async () => {
      const current = node()
      const choice = current ? await flows.askFolder(current) : null
      return current && choice ? flows.move(current, choice.target) : false
    },
    delete: async () => {
      const current = node()
      return current ? flows.remove(current) : false
    },
    ...(flows.history ? { history: async () => Boolean(node()) && flows.history!(path) } : {}),
    ...(flows.reveal
      ? {
          reveal: async () => {
            if (!node()) return false
            await flows.reveal!(path)
            return true
          },
        }
      : {}),
  }
}
