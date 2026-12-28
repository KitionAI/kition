import { hasWorkspaceOutline } from '@/services/workspaceFormats'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import type { SetStateAction, Dispatch } from 'react'
import {
  getDefaultWorkspaceTreeMetadata,
  getWorkspaceDisplayName,
  readRecentWorkspacePaths,
  readWorkspaceTreeMetadataMap,
  writeWorkspaceTreeMetadataMap,
  type WorkspaceTreeMetadata,
  type WorkspaceTreeMetadataMap,
} from '@/features/workspace/lib/workspacePersistence'
import {
  buildPrivateSectionTreeNodes,
  collectAllFolderPaths,
  flattenWorkspaceDocumentItems,
  flattenWorkspaceTreeNodes,
  foldersToExpand,
  hasOpenFolder,
} from '@/features/workspace/lib/workspaceTree'
import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import type { WorkspaceDocumentTreeItem } from '@/services/desktop'

export type UseWorkspaceTreeStateResult = {
  collapseAllFolders: () => void
  createMenuFolder: string | undefined
  createMenuOpen: boolean
  createMenuTriggerPath: string
  /** Opens every folder, or as many as the tree can show at once; false when some stayed closed. */
  expandAllFolders: () => boolean
  expandFolders: (paths: string[]) => void
  expandedPaths: Set<string>
  files: WorkspaceDocumentTreeItem[]
  flatTreeNodes: WorkspaceTreeNode[]
  /** Whether a folder is open at the workspace's first level. */
  foldersOpen: boolean
  hasFolders: boolean
  loading: boolean
  openCreateFormatMenu: (folder?: string, triggerPath?: string) => void
  recentWorkspacePaths: string[]
  rootPath: string
  setCreateMenuFolder: Dispatch<SetStateAction<string | undefined>>
  setCreateMenuOpen: Dispatch<SetStateAction<boolean>>
  setLoading: Dispatch<SetStateAction<boolean>>
  setRecentWorkspacePaths: Dispatch<SetStateAction<string[]>>
  setRootPath: Dispatch<SetStateAction<string>>
  setTreeItems: Dispatch<SetStateAction<WorkspaceDocumentTreeItem[]>>
  setWorkspaceItemIcon: (path: string, icon: string | null) => void
  toggleFolder: (path: string) => void
  treeItems: WorkspaceDocumentTreeItem[]
  treeMetadata: WorkspaceTreeMetadata
  updateTreeMetadata: (updater: (metadata: WorkspaceTreeMetadata) => WorkspaceTreeMetadata) => void
  workspaceDisplayName: string
  workspaceTreeNodes: WorkspaceTreeNode[]
}

export function useWorkspaceTreeState(): UseWorkspaceTreeStateResult {
  const [treeItems, setTreeItems] = useState<WorkspaceDocumentTreeItem[]>([])
  const [rootPath, setRootPath] = useState('')
  const [treeMetadataMap, setTreeMetadataMap] = useState<WorkspaceTreeMetadataMap>(
    () => readWorkspaceTreeMetadataMap(),
  )
  const [recentWorkspacePaths, setRecentWorkspacePaths] = useState<string[]>(() => readRecentWorkspacePaths())
  const [createMenuOpen, setCreateMenuOpen] = useState(false)
  const [createMenuFolder, setCreateMenuFolder] = useState<string | undefined>(undefined)
  // '' = sidebar header trigger. Any other value = the tree node path whose
  // inline `+` button opened the menu. The matching anchor is the only place
  // that renders the popup, so it ends up next to the actual trigger.
  const [createMenuTriggerPath, setCreateMenuTriggerPath] = useState('')
  const [loading, setLoading] = useState(true)

  const treeMetadata = useMemo<WorkspaceTreeMetadata>(
    () => treeMetadataMap[rootPath] ?? getDefaultWorkspaceTreeMetadata(),
    [treeMetadataMap, rootPath],
  )

  const files = useMemo(() => flattenWorkspaceDocumentItems(treeItems), [treeItems])
  const workspaceDisplayName = useMemo(() => getWorkspaceDisplayName(rootPath), [rootPath])
  const workspaceTreeNodes = useMemo(
    () => buildPrivateSectionTreeNodes(treeItems, treeMetadata),
    [treeItems, treeMetadata],
  )
  const flatTreeNodes = useMemo(
    () => flattenWorkspaceTreeNodes(workspaceTreeNodes),
    [workspaceTreeNodes],
  )

  const allFolderPaths = useMemo(() => collectAllFolderPaths(treeItems), [treeItems])
  const expandedPaths = useMemo(() => {
    const expandedFolders = new Set(treeMetadata.expandedFolders)
    const next = new Set<string>()
    // Folders default to collapsed. Only paths the user explicitly expanded
    // are rendered open, which keeps large workspaces cheap on first load.
    allFolderPaths.forEach((path) => {
      if (expandedFolders.has(path)) {
        next.add(path)
      }
    })
    // A file whose kit has an outline expands too: it lists its parts.
    files.forEach((file) => {
      if (hasWorkspaceOutline(file.path) && expandedFolders.has(file.path)) {
        next.add(file.path)
      }
    })
    return next
  }, [allFolderPaths, files, treeMetadata.expandedFolders])

  const updateTreeMetadata = useCallback((updater: (metadata: WorkspaceTreeMetadata) => WorkspaceTreeMetadata) => {
    setTreeMetadataMap((current) => {
      const bucket = current[rootPath] ?? getDefaultWorkspaceTreeMetadata()
      const next = updater(bucket)
      const nextMap = { ...current, [rootPath]: next }
      writeWorkspaceTreeMetadataMap(nextMap)
      return nextMap
    })
  }, [rootPath])

  const openCreateFormatMenu = useCallback((folder?: string, triggerPath: string = '') => {
    setCreateMenuFolder(folder)
    setCreateMenuTriggerPath(triggerPath)
    setCreateMenuOpen((value) => !value || createMenuTriggerPath !== triggerPath)
  }, [createMenuTriggerPath])

  const toggleFolder = useCallback((path: string) => {
    updateTreeMetadata((current) => {
      const expandedFolders = new Set(current.expandedFolders)
      if (expandedFolders.has(path)) {
        expandedFolders.delete(path)
      } else {
        expandedFolders.add(path)
      }
      return { ...current, expandedFolders: [...expandedFolders] }
    })
  }, [updateTreeMetadata])

  const expandFolders = useCallback((paths: string[]) => {
    const targets = paths.filter((path) => typeof path === 'string' && path.length > 0)
    if (targets.length === 0) {
      return
    }
    updateTreeMetadata((current) => {
      const expandedFolders = new Set(current.expandedFolders)
      const previousSize = expandedFolders.size
      targets.forEach((path) => expandedFolders.add(path))
      if (expandedFolders.size === previousSize) {
        return current
      }
      return { ...current, expandedFolders: [...expandedFolders] }
    })
  }, [updateTreeMetadata])

  const foldersOpen = useMemo(() => hasOpenFolder(workspaceTreeNodes, expandedPaths), [workspaceTreeNodes, expandedPaths])

  const expandAllFolders = useCallback(() => {
    const { folders, complete } = foldersToExpand(workspaceTreeNodes)
    updateTreeMetadata((current) => ({ ...current, expandedFolders: folders }))
    return complete
  }, [updateTreeMetadata, workspaceTreeNodes])

  const collapseAllFolders = useCallback(() => {
    updateTreeMetadata((current) => ({ ...current, expandedFolders: [] }))
  }, [updateTreeMetadata])

  // A reload may name folders to show open (the first-run setup names the ones it wrote).
  useEffect(() => {
    const handler = (event: Event) => {
      const folders = (event as CustomEvent<{ expandFolders?: string[] } | undefined>).detail?.expandFolders
      if (Array.isArray(folders)) expandFolders(folders)
    }
    window.addEventListener(WORKSPACE_RELOAD_EVENT, handler)
    return () => window.removeEventListener(WORKSPACE_RELOAD_EVENT, handler)
  }, [expandFolders])

  const setWorkspaceItemIcon = useCallback((path: string, icon: string | null) => {
    updateTreeMetadata((current) => {
      const nextIcons = { ...current.icons }
      if (icon) {
        nextIcons[path] = icon
      } else {
        delete nextIcons[path]
      }

      return {
        ...current,
        icons: nextIcons,
      }
    })
  }, [updateTreeMetadata])

  return {
    collapseAllFolders,
    createMenuFolder,
    createMenuOpen,
    createMenuTriggerPath,
    expandAllFolders,
    expandFolders,
    expandedPaths,
    files,
    flatTreeNodes,
    foldersOpen,
    hasFolders: allFolderPaths.size > 0,
    loading,
    openCreateFormatMenu,
    recentWorkspacePaths,
    rootPath,
    setCreateMenuFolder,
    setCreateMenuOpen,
    setLoading,
    setRecentWorkspacePaths,
    setRootPath,
    setTreeItems,
    setWorkspaceItemIcon,
    toggleFolder,
    treeItems,
    treeMetadata,
    updateTreeMetadata,
    workspaceDisplayName,
    workspaceTreeNodes,
  }
}
