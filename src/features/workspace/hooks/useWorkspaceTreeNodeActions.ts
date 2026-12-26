import { useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'
import { useConfirm } from '@kition/tessera/ui'
import { openFilesWithUnsavedEdits, openWithUnsavedEdits } from '@/features/kits/public'
import {
  syncDocumentFileDeleted,
  syncDocumentFileDuplicated,
  syncDocumentFileMoved,
  syncDocumentFolderDeleted,
  syncDocumentFolderMoved,
} from '@/features/workspace/lib/documentIdentity'
import type { UseWorkspaceTreeStateResult } from '@/features/workspace/hooks/useWorkspaceTreeState'
import type { WorkspaceTab, WorkspaceTreeDropPosition, WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import {
  inferWorkspaceItemFormat,
  isDuplicableWorkspaceFormat,
  remapWorkspaceBranchPath,
  renameWorkspaceDocumentPath,
  isSupportedWorkspaceFormat,
} from '@/features/workspace/lib/workspace'
import {
  readLastActiveDocumentPath,
  writeLastActiveDocumentPath,
} from '@/features/workspace/lib/workspacePersistence'
import type { WorkspaceTreeMetadata } from '@/features/workspace/lib/workspacePersistence'
import {
  getChildFolderPathForNode,
  getDocumentParentPath,
  moveWorkspaceTreeBranchMetadata,
  renameWorkspaceTreeBranchMetadata,
  removeWorkspaceTreeBranchMetadata,
  reorderWorkspaceTreeMetadata,
} from '@/features/workspace/lib/workspaceTree'
import {
  countWorkspaceFolderFiles,
  deleteWorkspaceDocument,
  deleteWorkspaceFolder,
  moveWorkspaceFolder,
  moveWorkspaceDocument,
  readWorkspaceDocument,
  writeWorkspaceDocument,
  type WorkspaceDocumentListResponse,
} from '@/services/desktop'

type UseWorkspaceTreeNodeActionsOptions = {
  activeDocumentPath: string
  activeResourcePath: string
  applyWorkspaceDocumentList: (
    response: WorkspaceDocumentListResponse,
    preferredPath?: string,
  ) => Promise<void>
  filterWorkspaceTabs: (predicate: (tab: WorkspaceTab) => boolean) => void
  refreshWorkspaceDocuments: (preferredPath?: string, options?: { silent?: boolean; treeOnly?: boolean }) => Promise<boolean>
  remapWorkspaceTabPaths: (sourcePath: string, targetPath: string, folder?: boolean) => void
  rootPath: string
  setActiveResourcePath: (path: string) => void
  setActiveWorkspaceTabId: (tabId: string) => void
  setAgentModifiedDocumentPaths: (updater: (current: Set<string>) => Set<string>) => void
  setError: (message: string) => void
  setFeedback: (message: string) => void
  setSaving: (value: boolean) => void
  treeState: Pick<
    UseWorkspaceTreeStateResult,
    'expandFolders' | 'flatTreeNodes' | 'updateTreeMetadata'
  >
}

/** What goes to the Trash with `node`: `childCount` pages the tree shows, of the `fileCount` files its folder holds. */
function getWorkspaceDeleteConfirmationMessage(
  node: Pick<WorkspaceTreeNode, 'title' | 'type' | 'folderPath'>,
  childCount: number,
  fileCount: number,
  t: TFunction<'workspace'>,
) {
  const name = node.title
  // The folder holds files the tree does not show (hidden ones, kinds Kition does not open): all are counted.
  if (fileCount > childCount) {
    return node.type === 'folder'
      ? t('tree.trashConfirm.folderWithFiles', { name, count: fileCount })
      : t('tree.trashConfirm.documentWithFolder', { name, folder: node.folderPath?.split('/').pop() ?? name, count: fileCount })
  }
  if (node.type === 'folder') {
    return childCount > 0
      ? t('tree.trashConfirm.folderWithPages', { name, count: childCount })
      : t('tree.trashConfirm.folder', { name })
  }
  return childCount > 0
    ? t('tree.trashConfirm.documentWithChildren', { name, count: childCount })
    : t('tree.trashConfirm.document', { name })
}

/**
 * Whether `node` (a file with its child pages, or a folder) holds a file open in its kit with
 * unsaved edits: a rename or move would open that kit again from the new path without them, and the
 * Trash gets the file as it was saved last.
 */
function holdsUnsavedKitEdits(node: WorkspaceTreeNode) {
  if (node.type === 'file' && openWithUnsavedEdits(node.path)) return true
  const inside = `${getChildFolderPathForNode(node)}/`
  return openFilesWithUnsavedEdits().some((path) => path.startsWith(inside))
}

export function useWorkspaceTreeNodeActions({
  activeDocumentPath,
  activeResourcePath,
  applyWorkspaceDocumentList,
  filterWorkspaceTabs,
  refreshWorkspaceDocuments,
  remapWorkspaceTabPaths,
  rootPath,
  setActiveResourcePath,
  setActiveWorkspaceTabId,
  setAgentModifiedDocumentPaths,
  setError,
  setFeedback,
  setSaving,
  treeState,
}: UseWorkspaceTreeNodeActionsOptions) {
  const { expandFolders, flatTreeNodes, updateTreeMetadata } = treeState
  const confirm = useConfirm()
  const { t } = useTranslation('workspace')

  /** Asks, then moves `node` to the system Trash and closes its tabs; true once it is there. */
  const deleteDocumentNode = useCallback(async (node: WorkspaceTreeNode) => {
    if (node.virtual) {
      return false
    }
    if (node.type === 'file' && !isSupportedWorkspaceFormat(node.format || inferWorkspaceItemFormat(node.path))) {
      setError(t('errors.fileTypeNotDeletable'))
      return false
    }

    const childFolderPath = getChildFolderPathForNode(node)
    const childPrefix = `${childFolderPath}/`
    const isFolder = node.type === 'folder'

    const childCount = flatTreeNodes
      .filter((item) => item.path.startsWith(childPrefix) && item.type === 'file')
      .length
    let fileCount = 0
    try {
      if (node.folderPath) fileCount = await countWorkspaceFolderFiles(node.folderPath)
    } catch (requestError: any) {
      // What the person would be asked about cannot be told: nothing is moved.
      setError(requestError?.message || t('errors.trashFolderFailed'))
      return false
    }
    const message = getWorkspaceDeleteConfirmationMessage(node, childCount, fileCount, t)
    if (!(await confirm({
      message: holdsUnsavedKitEdits(node) ? `${message} ${t('tree.trashConfirm.unsaved')}` : message,
      confirmLabel: t('tree.delete'),
      variant: 'danger',
    }))) {
      return false
    }

    setSaving(true)
    setError('')
    setFeedback('')

    try {
      const response = isFolder
        ? await deleteWorkspaceFolder(node.path)
        : await deleteWorkspaceDocument(node.path, { withFolder: Boolean(node.folderPath) })
      await (isFolder ? syncDocumentFolderDeleted(rootPath, node.path) : syncDocumentFileDeleted(rootPath, node.path))
      updateTreeMetadata((current) => removeWorkspaceTreeBranchMetadata(current, node.path, childFolderPath))
      setAgentModifiedDocumentPaths(
        (current) => new Set([...current].filter((path) => path !== node.path && !path.startsWith(childPrefix))),
      )
      filterWorkspaceTabs(
        (tab) => (
          tab.type !== 'file-viewer'
          || (tab.path !== node.path && !tab.path.startsWith(childPrefix))
        ),
      )

      if (activeResourcePath === node.path || activeResourcePath.startsWith(childPrefix)) {
        setActiveResourcePath('')
      }
      if (activeDocumentPath === node.path || activeDocumentPath.startsWith(childPrefix)) {
        setActiveWorkspaceTabId('')
      }

      const lastActivePath = readLastActiveDocumentPath()
      if (lastActivePath === node.path || lastActivePath.startsWith(childPrefix)) {
        writeLastActiveDocumentPath('')
      }

      await applyWorkspaceDocumentList(response)
      setFeedback(isFolder ? 'Folder moved to Trash' : 'Document moved to Trash')
      return true
    } catch (requestError: any) {
      setError(requestError?.message || (isFolder ? t('errors.trashFolderFailed') : t('errors.trashDocumentFailed')))
      return false
    } finally {
      setSaving(false)
    }
  }, [
    activeDocumentPath,
    activeResourcePath,
    applyWorkspaceDocumentList,
    confirm,
    filterWorkspaceTabs,
    flatTreeNodes,
    rootPath,
    setActiveResourcePath,
    setActiveWorkspaceTabId,
    setAgentModifiedDocumentPaths,
    setError,
    setFeedback,
    setSaving,
    t,
    updateTreeMetadata,
  ])

  const dropWorkspaceNode = useCallback(async (
    draggedPath: string,
    targetPath: string,
    position: WorkspaceTreeDropPosition = 'inside',
  ) => {
    if (!draggedPath || draggedPath === targetPath) {
      return
    }

    const draggedNode = flatTreeNodes.find((node) => node.path === draggedPath)
    const targetNode = flatTreeNodes.find((node) => node.path === targetPath)

    if (!draggedNode || !targetNode || draggedNode.virtual) {
      return
    }

    // Cannot drag a node into its own subtree.
    if (targetPath === draggedNode.path || targetPath.startsWith(`${draggedNode.path}/`)) {
      return
    }

    // inside = move into the target (the folder itself / the file's same-named child folder);
    // before/after = place at the target's own level. Note: in the tree, files "absorb" a
    // same-named folder, so displayParent (used for ordering metadata) and destinationFolder
    // (the filesystem directory passed to the backend move) may differ. A child's parentPath
    // is always equal to its parent's path.
    const destinationFolder = position === 'inside'
      ? getChildFolderPathForNode(targetNode)
      : getDocumentParentPath(targetNode.filePath || targetNode.path)
    const displayParent = position === 'inside' ? targetNode.path : targetNode.parentPath

    // The dragged item is already at the target level: inside is a no-op; before/after just reorders on the client.
    if (draggedNode.parentPath === displayParent) {
      if (position === 'inside') {
        return
      }
      updateTreeMetadata((current) => reorderWorkspaceTreeMetadata(current, flatTreeNodes, draggedPath, targetPath, position))
      return
    }

    const buildSiblingOrder = (movedPath: string) => {
      const order = flatTreeNodes
        .filter((node) => node.parentPath === displayParent && node.path !== movedPath)
        .map((node) => node.path)
      const targetIndex = order.indexOf(targetPath)
      const insertAt = targetIndex < 0
        ? order.length
        : position === 'after' ? targetIndex + 1 : targetIndex
      order.splice(insertAt, 0, movedPath)
      return order
    }

    const applyMovedMetadata = (current: WorkspaceTreeMetadata, movedPath: string) => {
      const moved = moveWorkspaceTreeBranchMetadata(current, draggedNode, movedPath)
      if (position === 'inside') {
        return moved
      }
      return {
        ...moved,
        order: { ...moved.order, [displayParent]: buildSiblingOrder(movedPath) },
      }
    }

    if (holdsUnsavedKitEdits(draggedNode)) {
      setError(t('errors.saveBeforeOrganizing', { name: draggedNode.title }))
      return
    }

    if (draggedNode.type === 'folder') {
      if (destinationFolder === draggedNode.path || destinationFolder.startsWith(`${draggedNode.path}/`)) {
        setError(t('errors.folderIntoItself'))
        return
      }

      setSaving(true)
      setError('')
      setFeedback('')

      try {
        const response = await moveWorkspaceFolder({
          path: draggedNode.path,
          target_folder: destinationFolder,
        })
        const movedPath = response.moved_path
        await syncDocumentFolderMoved(rootPath, draggedNode.path, movedPath)
        updateTreeMetadata((current) => applyMovedMetadata(current, movedPath))
        remapWorkspaceTabPaths(draggedNode.path, movedPath, true)
        if (destinationFolder) {
          expandFolders([destinationFolder])
        }
        await applyWorkspaceDocumentList(
          response,
          activeDocumentPath.startsWith(`${draggedNode.path}/`)
            ? remapWorkspaceBranchPath(activeDocumentPath, draggedNode.path, movedPath, true)
            : undefined,
        )
        setFeedback(`Moved folder "${draggedNode.title}"`)
      } catch (requestError: any) {
        setError(requestError?.message || t('errors.moveFolderFailed'))
      } finally {
        setSaving(false)
      }
      return
    }

    const draggedChildFolder = getChildFolderPathForNode(draggedNode)
    if (destinationFolder === draggedChildFolder || destinationFolder.startsWith(`${draggedChildFolder}/`)) {
      setError(t('errors.pageIntoChild'))
      return
    }

    setSaving(true)
    setError('')
    setFeedback('')

    try {
      const movedDocument = await moveWorkspaceDocument({
        path: draggedNode.path,
        target_folder: destinationFolder,
      })
      await syncDocumentFileMoved(rootPath, draggedNode.path, movedDocument.path)
      updateTreeMetadata((current) => applyMovedMetadata(current, movedDocument.path))
      remapWorkspaceTabPaths(draggedNode.path, movedDocument.path)
      const expandTargets: string[] = []
      if (destinationFolder) expandTargets.push(destinationFolder)
      if (position === 'inside') expandTargets.push(targetNode.path)
      if (expandTargets.length > 0) expandFolders(expandTargets)
      setFeedback(position === 'inside' ? `Moved under ${targetNode.title}` : `Moved "${draggedNode.title}"`)
      await refreshWorkspaceDocuments(movedDocument.path)
    } catch (requestError: any) {
      setError(requestError?.message || t('errors.movePageFailed'))
    } finally {
      setSaving(false)
    }
  }, [
    activeDocumentPath,
    applyWorkspaceDocumentList,
    expandFolders,
    flatTreeNodes,
    refreshWorkspaceDocuments,
    remapWorkspaceTabPaths,
    rootPath,
    setError,
    setFeedback,
    setSaving,
    t,
    updateTreeMetadata,
  ])

  const duplicateDocumentNode = useCallback(async (node: WorkspaceTreeNode) => {
    if (node.virtual || node.type !== 'file' || !isDuplicableWorkspaceFormat(node.format)) {
      setError(t('errors.onlyWorkspaceItemsDuplicable'))
      return
    }

    const parentFolder = getDocumentParentPath(node.filePath || node.path)
    const extension = node.name.match(/\.[^./]+$/)?.[0] || ''
    const stem = extension ? node.name.slice(0, -extension.length) : node.name
    // macOS and Windows take names that differ only in letter case, or in how an accent is encoded, for the same file.
    const sameName = (path: string) => path.normalize('NFC').toLowerCase()
    const existingPaths = new Set(flatTreeNodes.map((item) => sameName(item.path)))
    let copyPath = parentFolder ? `${parentFolder}/${stem} copy${extension}` : `${stem} copy${extension}`
    let index = 2
    while (existingPaths.has(sameName(copyPath))) {
      const nextName = `${stem} copy ${index}${extension}`
      copyPath = parentFolder ? `${parentFolder}/${nextName}` : nextName
      index += 1
    }

    setSaving(true)
    setError('')
    setFeedback('')

    try {
      const source = await readWorkspaceDocument(node.path)
      const created = await writeWorkspaceDocument(copyPath, source.content, { expectedMissing: true })
      if (/\.(md|markdown)$/i.test(created.path)) {
        // The copy is a new document: it gets its own identity when first opened.
        await syncDocumentFileDuplicated(rootPath, node.path, created.path)
      }
      setFeedback(`Duplicated "${node.title}"`)
      await refreshWorkspaceDocuments(created.path)
    } catch (requestError: any) {
      // A file took the name since the tree was read: nothing was written.
      const taken = requestError?.message === 'WORKSPACE_SAVE_CONFLICT'
      setError((!taken && requestError?.message) || t('errors.duplicatePageFailed'))
    } finally {
      setSaving(false)
    }
  }, [
    flatTreeNodes,
    rootPath,
    refreshWorkspaceDocuments,
    setError,
    setFeedback,
    setSaving,
    t,
  ])

  /** Renames `node` to `nextTitle`; its new path, or null when nothing was renamed. */
  const renameWorkspaceNode = useCallback(async (node: WorkspaceTreeNode, nextTitle: string): Promise<string | null> => {
    const trimmed = String(nextTitle || '').trim()
    if (node.virtual || !trimmed || trimmed === node.title) {
      return null
    }
    if (holdsUnsavedKitEdits(node)) {
      setError(t('errors.saveBeforeOrganizing', { name: node.title }))
      return null
    }

    setSaving(true)
    setError('')
    setFeedback('')

    try {
      if (node.type === 'folder') {
        const response = await moveWorkspaceFolder({ path: node.path, target_name: trimmed })
        const movedPath = response.moved_path
        await syncDocumentFolderMoved(rootPath, node.path, movedPath)
        updateTreeMetadata((current) => (
          renameWorkspaceTreeBranchMetadata(current, flatTreeNodes, node, movedPath)
        ))
        remapWorkspaceTabPaths(node.path, movedPath, true)
        await applyWorkspaceDocumentList(
          response,
          activeDocumentPath.startsWith(`${node.path}/`)
            ? remapWorkspaceBranchPath(activeDocumentPath, node.path, movedPath, true)
            : undefined,
        )
        setFeedback(t('feedback.renamed'))
        return movedPath
      }

      const targetName = renameWorkspaceDocumentPath(node.path, trimmed).split('/').pop() || ''
      const moved = await moveWorkspaceDocument({ path: node.path, target_name: targetName })
      await syncDocumentFileMoved(rootPath, node.path, moved.path)
      updateTreeMetadata((current) => (
        renameWorkspaceTreeBranchMetadata(current, flatTreeNodes, node, moved.path)
      ))
      remapWorkspaceTabPaths(node.path, moved.path)
      setFeedback(t('feedback.renamed'))
      await refreshWorkspaceDocuments(moved.path)
      return moved.path
    } catch (requestError: any) {
      setError(requestError?.message || t('errors.renameFailed'))
      return null
    } finally {
      setSaving(false)
    }
  }, [
    activeDocumentPath,
    applyWorkspaceDocumentList,
    refreshWorkspaceDocuments,
    remapWorkspaceTabPaths,
    rootPath,
    setError,
    setFeedback,
    setSaving,
    t,
    updateTreeMetadata,
  ])

  /** Moves `node` into `targetNode` (the root when null); true once it moved. */
  const moveWorkspaceNodeToFolder = useCallback(async (
    node: WorkspaceTreeNode,
    targetNode: WorkspaceTreeNode | null,
  ) => {
    if (node.virtual) {
      return false
    }

    const destinationFolder = targetNode ? getChildFolderPathForNode(targetNode) : ''
    const currentFolder = getDocumentParentPath(node.filePath || node.path)
    if (currentFolder === destinationFolder) {
      setFeedback(t('feedback.alreadyInLocation'))
      return false
    }
    if (destinationFolder === node.path || destinationFolder.startsWith(`${node.path}/`)) {
      setError(t('errors.itemIntoItself'))
      return false
    }
    if (holdsUnsavedKitEdits(node)) {
      setError(t('errors.saveBeforeOrganizing', { name: node.title }))
      return false
    }

    if (node.type === 'folder') {
      setSaving(true)
      setError('')
      setFeedback('')
      try {
        const response = await moveWorkspaceFolder({ path: node.path, target_folder: destinationFolder })
        const movedPath = response.moved_path
        await syncDocumentFolderMoved(rootPath, node.path, movedPath)
        updateTreeMetadata((current) => moveWorkspaceTreeBranchMetadata(current, node, movedPath))
        remapWorkspaceTabPaths(node.path, movedPath, true)
        {
          const expandTargets: string[] = []
          if (destinationFolder) expandTargets.push(destinationFolder)
          if (targetNode) expandTargets.push(targetNode.path)
          if (expandTargets.length > 0) expandFolders(expandTargets)
        }
        await applyWorkspaceDocumentList(
          response,
          activeDocumentPath.startsWith(`${node.path}/`)
            ? remapWorkspaceBranchPath(activeDocumentPath, node.path, movedPath, true)
            : undefined,
        )
        setFeedback(targetNode ? `Moved folder "${node.title}" to ${targetNode.title}` : `Moved folder "${node.title}" to root`)
        return true
      } catch (requestError: any) {
        setError(requestError?.message || t('errors.moveFolderFailed'))
        return false
      } finally {
        setSaving(false)
      }
    }

    const draggedChildFolder = getChildFolderPathForNode(node)
    if (destinationFolder === draggedChildFolder || destinationFolder.startsWith(`${draggedChildFolder}/`)) {
      setError(t('errors.pageIntoChild'))
      return false
    }

    setSaving(true)
    setError('')
    setFeedback('')
    try {
      const moved = await moveWorkspaceDocument({ path: node.path, target_folder: destinationFolder })
      await syncDocumentFileMoved(rootPath, node.path, moved.path)
      updateTreeMetadata((current) => moveWorkspaceTreeBranchMetadata(current, node, moved.path))
      remapWorkspaceTabPaths(node.path, moved.path)
      {
        const expandTargets: string[] = []
        if (destinationFolder) expandTargets.push(destinationFolder)
        if (targetNode) expandTargets.push(targetNode.path)
        if (expandTargets.length > 0) expandFolders(expandTargets)
      }
      setFeedback(targetNode ? `Moved under ${targetNode.title}` : 'Moved to root')
      await refreshWorkspaceDocuments(moved.path)
      return true
    } catch (requestError: any) {
      setError(requestError?.message || t('errors.movePageFailed'))
      return false
    } finally {
      setSaving(false)
    }
  }, [
    activeDocumentPath,
    applyWorkspaceDocumentList,
    expandFolders,
    refreshWorkspaceDocuments,
    remapWorkspaceTabPaths,
    rootPath,
    setError,
    setFeedback,
    setSaving,
    t,
    updateTreeMetadata,
  ])

  return {
    deleteDocumentNode,
    dropWorkspaceNode,
    duplicateDocumentNode,
    moveWorkspaceNodeToFolder,
    renameWorkspaceNode,
  }
}
