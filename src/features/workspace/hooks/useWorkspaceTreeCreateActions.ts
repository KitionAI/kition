import { useCallback } from 'react'
import i18next from 'i18next'
import { useTranslation } from 'react-i18next'
import { createDocumentWorkspaceEntry, type DocumentCreationPreset } from '@/features/workspace/templates/documentCreation'
import type { ApplyWorkspaceDocument } from '@/features/workspace/hooks/workspaceTreeActionShared'
import type { UseWorkspaceTreeStateResult } from '@/features/workspace/hooks/useWorkspaceTreeState'
import { getChildFolderPathForNode, insertWorkspaceTreeDocumentItem } from '@/features/workspace/lib/workspaceTree'
import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { createWorkspaceFolder, importWorkspaceFile, type WorkspaceDocument } from '@/services/desktop'

type UseWorkspaceTreeCreateActionsOptions = {
  activeDocumentPath: string
  applyWorkspaceDocument: ApplyWorkspaceDocument
  refreshWorkspaceDocuments: (preferredPath?: string, options?: { silent?: boolean; treeOnly?: boolean }) => Promise<boolean>
  rootPath: string
  setError: (message: string) => void
  setFeedback: (message: string) => void
  setSaving: (value: boolean) => void
  treeState: Pick<
    UseWorkspaceTreeStateResult,
    'expandFolders' | 'openCreateFormatMenu' | 'setCreateMenuOpen' | 'setTreeItems'
  >
}

export function useWorkspaceTreeCreateActions({
  activeDocumentPath,
  applyWorkspaceDocument,
  refreshWorkspaceDocuments,
  rootPath,
  setError,
  setFeedback,
  setSaving,
  treeState,
}: UseWorkspaceTreeCreateActionsOptions) {
  const { t } = useTranslation('workspace')
  const { expandFolders, openCreateFormatMenu, setCreateMenuOpen, setTreeItems } = treeState

  /** Makes a note in `folder` (the workspace root when empty), blank or from a template, and opens it. */
  const createDocument = useCallback(async (folder?: string, preset?: DocumentCreationPreset): Promise<boolean> => {
    setSaving(true)
    setError('')
    setFeedback('')
    setCreateMenuOpen(false)

    try {
      const document = await createDocumentWorkspaceEntry({ folder, preset })
      // The person made it: it counts as a document they opened (Getting Started).
      void applyWorkspaceDocument(document, { by: 'person' })
      expandFolders(getAncestorFolderPaths(document.path))
      setFeedback(t('workspace:feedback.documentCreated'))

      setTreeItems((current) => insertWorkspaceTreeDocumentItem(current, document))
      return true
    } catch (requestError: any) {
      setError(requestError?.message || t('errors.createDocumentFailed'))
      return false
    } finally {
      setSaving(false)
    }
  }, [
    applyWorkspaceDocument,
    expandFolders,
    setCreateMenuOpen,
    setError,
    setFeedback,
    setSaving,
    setTreeItems,
    t,
  ])

  const createFolder = useCallback(async (folderOverride?: string, name?: string) => {
    const defaultName = t('folderDialog.placeholder')
    const nextName = String(name || '').trim() || defaultName
    setSaving(true)
    setError('')
    setFeedback('')
    setCreateMenuOpen(false)

    try {
      const response = await createWorkspaceFolder({
        parent_folder: folderOverride || '',
        name: nextName,
      })
      expandFolders([folderOverride, response.created_path].filter((p): p is string => Boolean(p)))
      setFeedback(t('feedback.folderCreated'))

      await refreshWorkspaceDocuments(activeDocumentPath || undefined, { silent: true, treeOnly: true })
      return true
    } catch (requestError: any) {
      setError(requestError?.message || t('errors.createFolderFailed'))
      return false
    } finally {
      setSaving(false)
    }
  }, [
    activeDocumentPath,
    expandFolders,
    refreshWorkspaceDocuments,
    setCreateMenuOpen,
    setError,
    setFeedback,
    setSaving,
    t,
  ])

  const createDocumentInside = useCallback(async (node: WorkspaceTreeNode) => {
    const folder = getChildFolderPathForNode(node)
    expandFolders([node.path, folder])
    openCreateFormatMenu(folder, node.path)
  }, [expandFolders, openCreateFormatMenu])

  const importBrowserFiles = useCallback(async (
    inputs: WorkspaceImportInput[],
    folder?: string,
  ): Promise<string[]> => {
    const entries = inputs
      .map(toImportEntry)
      .filter((entry): entry is WorkspaceImportEntry => Boolean(entry && entry.file && entry.relativePath))
    if (!entries.length) {
      return []
    }
    setSaving(true)
    setError('')
    setFeedback('')
    setCreateMenuOpen(false)

    const importedPaths: string[] = []
    const expandedFolders = new Set<string>()
    try {
      for (const entry of entries) {
        const destFolder = joinWorkspaceFolderPath(folder, getRelativeDir(entry.relativePath))
        const filename = getRelativeBase(entry.relativePath)
        const base64 = await readFileAsBase64(entry.file)
        const response = await importWorkspaceFile({
          folder: destFolder,
          filename,
          base64_content: base64,
        })
        if (response?.imported_path) {
          importedPaths.push(response.imported_path)
          if (destFolder) {
            expandedFolders.add(destFolder)
          }
        }
      }
      if (importedPaths.length) {
        setFeedback(`Imported ${importedPaths.length} ${importedPaths.length === 1 ? 'file' : 'files'}`)
        if (folder) {
          expandedFolders.add(folder)
        }
        if (expandedFolders.size) {
          expandFolders([...expandedFolders])
        }
        await refreshWorkspaceDocuments(undefined, { silent: true })
      }
      return importedPaths
    } catch (requestError: any) {
      setError(requestError?.message || t('errors.importFilesFailed'))
      return importedPaths
    } finally {
      setSaving(false)
    }
  }, [
    expandFolders,
    refreshWorkspaceDocuments,
    setCreateMenuOpen,
    setError,
    setFeedback,
    setSaving,
  ])

  return {
    createDocument,
    createDocumentInside,
    createFolder,
    importBrowserFiles,
  }
}

function readFileAsBase64(file: File): Promise<string> {
  const failed = () => new Error(i18next.t('errors.readFileFailed', { ns: 'workspace', name: file.name }))
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(failed())
    reader.onload = () => {
      const result = reader.result
      if (typeof result !== 'string') {
        reject(failed())
        return
      }
      const commaIndex = result.indexOf(',')
      resolve(commaIndex >= 0 ? result.slice(commaIndex + 1) : result)
    }
    reader.readAsDataURL(file)
  })
}

export type WorkspaceImportEntry = {
  file: File
  relativePath: string
}

export type WorkspaceImportInput = File | WorkspaceImportEntry

function toImportEntry(input: WorkspaceImportInput): WorkspaceImportEntry | null {
  if (!input) {
    return null
  }
  if (input instanceof File) {
    if (!input.name) {
      return null
    }
    return { file: input, relativePath: input.name }
  }
  if (!input.file || !input.file.name) {
    return null
  }
  const relativePath = sanitizeRelativePath(input.relativePath) || input.file.name
  return { file: input.file, relativePath }
}

function sanitizeRelativePath(relativePath: string | undefined): string {
  if (!relativePath) {
    return ''
  }
  return String(relativePath)
    .replace(/\\+/g, '/')
    .split('/')
    .filter((segment) => segment && segment !== '.' && segment !== '..')
    .join('/')
}

function getRelativeDir(relativePath: string): string {
  const idx = relativePath.lastIndexOf('/')
  return idx >= 0 ? relativePath.slice(0, idx) : ''
}

function getRelativeBase(relativePath: string): string {
  const idx = relativePath.lastIndexOf('/')
  return idx >= 0 ? relativePath.slice(idx + 1) : relativePath
}

function joinWorkspaceFolderPath(base: string | undefined, sub: string): string {
  const baseSegments = (base || '')
    .replace(/\\+/g, '/')
    .split('/')
    .filter(Boolean)
  const subSegments = sub
    .split('/')
    .filter(Boolean)
  return [...baseSegments, ...subSegments].join('/')
}

function getAncestorFolderPaths(filePath: string): string[] {
  const segments = String(filePath || '').replace(/\\+/g, '/').split('/').filter(Boolean)
  if (segments.length <= 1) return []
  const result: string[] = []
  for (let i = 1; i < segments.length; i++) {
    result.push(segments.slice(0, i).join('/'))
  }
  return result
}
