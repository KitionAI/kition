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

/** Who opens a document: the person, or an agent working in the workspace. */
export type DocumentOpener = 'person' | 'agent'

/**
 * The person opened or made a document of `format`: Getting Started's "open a file", and its kind
 * (the kit that opens it) for "a second kind of document" (kept on this computer only).
 */
function recordOpened(format: WorkspaceDocumentFormat) {
  void recordOpenedDocument(kitForWorkspaceFormat(format, { views: true })?.name ?? null)
}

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

  /**
   * Shows a file read or made elsewhere (a new file, the last one open at startup) in its tab. Only
   * a document the person just made (`by: 'person'`, a new note) counts for Getting Started.
   */
  function applyWorkspaceDocument(document: WorkspaceDocument, { by }: { by?: 'person' } = {}) {
    const format = document.format || inferWorkspaceItemFormat(document.path)
    writeLastActiveDocumentPath(document.path)
    setActiveResourcePath(document.path)
    onOpenFileViewerTab(document.path, format)
    if (by === 'person') recordOpened(format)
    return Promise.resolve()
  }

  /**
   * Opens a file in its tab: the kit's editor, or the Viewer for a file no kit edits. `by` says who
   * asked: the person (the default), or an agent, whose opens never count for Getting Started.
   */
  function openDocument(path: string, { by = 'person' }: { by?: DocumentOpener } = {}) {
    onError('')
    onFeedback('')
    const format = files.find((item) => item.path === path)?.format || inferWorkspaceItemFormat(path)
    writeLastActiveDocumentPath(path)
    flushSync(() => {
      setActiveResourcePath(path)
    })
    onOpenFileViewerTab(path, format)
    if (by === 'person') recordOpened(format)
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
