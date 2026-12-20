import type { Dispatch, SetStateAction } from 'react'
import { useEffect, useState } from 'react'
import { flushSync } from 'react-dom'
import { noteWorkspaceFiles, pruneDocumentStoreOnOpen } from '@/lib/documentIndex'
import { inferWorkspaceItemFormat } from '@/features/workspace/lib/workspace'
import { writeLastActiveDocumentPath } from '@/features/workspace/lib/workspacePersistence'
import { recordOpenedDocument } from '@/services/desktopState'
import { kitForWorkspaceFormat } from '@/services/workspaceFormats'
import {
  listWorkspaceDocuments,
  subscribeWorkspaceDocumentExternalChanges,
  type WorkspaceDocument,
  type WorkspaceDocumentFormat,
  type WorkspaceDocumentTreeItem,
} from '@/services/desktop'

type UseWorkspaceFileOpenerOptions = {
  files: WorkspaceDocumentTreeItem[]
  /** The workspace root; empty until the workspace is listed. */
  rootPath?: string
  onError: (message: string) => void
  onFeedback: (message: string) => void
  onOpenFileViewerTab: (path: string, format: WorkspaceDocumentFormat) => void
  setTreeItems: Dispatch<SetStateAction<WorkspaceDocumentTreeItem[]>>
}

/**
 * Opens the workspace's files, each in its file tab: a kit's editor, or the read-only Viewer for a
 * file no kit of this build edits. Keeps the tree in step with files added or
 * removed on disk, and the document store's index in step with the workspace.
 */
export function useWorkspaceFileOpener({
  files,
  rootPath = '',
  onError,
  onFeedback,
  onOpenFileViewerTab,
  setTreeItems,
}: UseWorkspaceFileOpenerOptions) {
  /** The file the tree shows as selected. */
  const [activeResourcePath, setActiveResourcePath] = useState('')

  /** Shows a file read or made elsewhere (a new file, the last one open at startup) in its tab. */
  function applyWorkspaceDocument(document: WorkspaceDocument) {
    const format = document.format || inferWorkspaceItemFormat(document.path)
    writeLastActiveDocumentPath(document.path)
    setActiveResourcePath(document.path)
    onOpenFileViewerTab(document.path, format)
    return Promise.resolve()
  }

  /** Opens a file in its tab: the kit's editor, or the Viewer for a file no kit edits. */
  function openDocument(path: string) {
    onError('')
    onFeedback('')
    const format = files.find((item) => item.path === path)?.format || inferWorkspaceItemFormat(path)
    writeLastActiveDocumentPath(path)
    flushSync(() => {
      setActiveResourcePath(path)
    })
    onOpenFileViewerTab(path, format)
    // The person opened a file: the checklist's first item, and its kind (the kit that opens it)
    // for "a second kind of document" (kept on this computer only).
    void recordOpenedDocument(kitForWorkspaceFormat(format, { views: true })?.name ?? null)
    return Promise.resolve()
  }

  // A file the tree should show appeared or went away.
  useEffect(() => subscribeWorkspaceDocumentExternalChanges((change) => {
    if (change.eventType === 'add' || change.eventType === 'unlink') {
      void listWorkspaceDocuments()
        .then((workspace) => setTreeItems(workspace.items || []))
        .catch(() => {})
    }
  }), [setTreeItems])

  // The workspace opened: drop the KDM states of documents deleted before (once per window). The tree's files
  // spare the store a listing of the workspace each time a document opens.
  useEffect(() => {
    void pruneDocumentStoreOnOpen(rootPath)
  }, [rootPath])
  useEffect(() => {
    noteWorkspaceFiles(rootPath, files)
  }, [rootPath, files])

  return { activeResourcePath, setActiveResourcePath, applyWorkspaceDocument, openDocument }
}
