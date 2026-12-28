import type { Dispatch, SetStateAction } from 'react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { noteWorkspaceFiles, pruneDocumentStoreOnOpen } from '@/lib/documentIndex'
import { inferWorkspaceItemFormat } from '@/features/workspace/lib/workspace'
import { readRecentFiles, rememberRecentFile } from '@/features/workspace/lib/recentFiles'
import { writeLastActiveDocumentPath } from '@/features/workspace/lib/workspacePersistence'
import { recordOpenedOnceShown } from '@/features/workspace/lib/checklistOpens'
import {
  listWorkspaceDocuments,
  subscribeWorkspaceDocumentExternalChanges,
  type WorkspaceDocument,
  type WorkspaceDocumentFormat,
  type WorkspaceDocumentTreeItem,
} from '@/services/desktop'

/** Who opens a document: the person, or an agent working in the workspace. */
export type DocumentOpener = 'person' | 'agent'

/** How an agent opens a file: out of the person's sight, to read or edit it; or shown because the person asked. */
export type AgentOpen = { unseen?: boolean; asked?: boolean }

type UseWorkspaceFileOpenerOptions = {
  files: WorkspaceDocumentTreeItem[]
  /** The workspace root; empty until the workspace is listed. */
  rootPath?: string
  onError: (message: string) => void
  onFeedback: (message: string) => void
  /** `forAgent`: an agent opens it, not the person. */
  onOpenFileViewerTab: (path: string, format: WorkspaceDocumentFormat, forAgent?: AgentOpen) => void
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
  /** The person's opens still waiting for their editor or Viewer to show the file (Getting Started), by path. */
  const waitingOpens = useRef(new Map<string, AbortController>())

  /**
   * Counts the open of `path` for Getting Started once it shows, when the person opened it. The open
   * before of the same path stops waiting: the latest open decides (an agent's or the one at launch
   * counts for nothing).
   */
  function countOpen(path: string, format: WorkspaceDocumentFormat, by: DocumentOpener | undefined) {
    waitingOpens.current.get(path)?.abort()
    waitingOpens.current.delete(path)
    if (by !== 'person') return
    const waiting = new AbortController()
    waitingOpens.current.set(path, waiting)
    void recordOpenedOnceShown(format, { path }, waiting.signal).then(() => {
      if (waitingOpens.current.get(path) === waiting) waitingOpens.current.delete(path)
    })
  }

  // A wait begun in this workspace ends with it: the same path in another workspace is another file.
  useEffect(() => {
    const waiting = waitingOpens.current
    return () => {
      waiting.forEach((each) => each.abort())
      waiting.clear()
    }
  }, [rootPath])
  /** The files opened last in this workspace, newest first (the workspace's home lists them). */
  const [recentPaths, setRecentPaths] = useState<string[]>(() => readRecentFiles(rootPath))
  // The workspace open now, also for a call that began before the workspace changed.
  const rootRef = useRef(rootPath)
  useLayoutEffect(() => {
    rootRef.current = rootPath
    setRecentPaths(readRecentFiles(rootPath))
  }, [rootPath])
  /** Puts `path` first among workspace `root`'s recent files; the list shown is the open workspace's. */
  const remember = (root: string, path: string) => {
    const next = rememberRecentFile(root, path)
    if (root === rootRef.current) setRecentPaths(next)
  }

  /**
   * Shows a file read or made elsewhere (a new file, the last one open at startup) in its tab. Only
   * a document the person just made (`by: 'person'`, a new note) counts for Getting Started. `root`
   * is the workspace it was read from, when the caller knows it.
   */
  function applyWorkspaceDocument(document: WorkspaceDocument, { by, root = rootRef.current }: { by?: 'person'; root?: string } = {}) {
    const format = document.format || inferWorkspaceItemFormat(document.path)
    writeLastActiveDocumentPath(document.path)
    remember(root, document.path)
    setActiveResourcePath(document.path)
    onOpenFileViewerTab(document.path, format)
    countOpen(document.path, format, by)
    return Promise.resolve()
  }

  /**
   * Opens a file in its tab: the kit's editor, or the Viewer for a file no kit edits. `by` says who
   * asked: the person (the default), or an agent, whose opens leave the person where they are: they
   * select nothing in the tree, are no recent file, and never count for Getting Started.
   */
  function openDocument(path: string, { by = 'person', ...forAgent }: { by?: DocumentOpener } & AgentOpen = {}) {
    const format = files.find((item) => item.path === path)?.format || inferWorkspaceItemFormat(path)
    if (by === 'agent') {
      onOpenFileViewerTab(path, format, forAgent)
      if (!forAgent.unseen) countOpen(path, format, by)
      return Promise.resolve()
    }
    onError('')
    onFeedback('')
    writeLastActiveDocumentPath(path)
    remember(rootRef.current, path)
    flushSync(() => {
      setActiveResourcePath(path)
    })
    onOpenFileViewerTab(path, format)
    countOpen(path, format, by)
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

  return { activeResourcePath, setActiveResourcePath, applyWorkspaceDocument, openDocument, recentPaths }
}
