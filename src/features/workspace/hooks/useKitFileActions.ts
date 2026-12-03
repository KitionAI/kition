import { useCallback, useEffect, useRef, useState } from 'react'

import { documentFileActions, type DocumentFileFlows } from '@/features/workspace/lib/documentFileActions'
import type { WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { getMoveDestinations } from '@/features/workspace/lib/workspaceTree'

/**
 * A New the kit's File menu asked for, answered when the sidebar's create menu closes: done when
 * the person chose an item in it (`chosen`), not when they dismissed it.
 */
export function useNewDocumentRequest(createMenuOpen: boolean) {
  const pending = useRef<{ resolve: (done: boolean) => void; opened: boolean; chosen: boolean } | null>(null)
  useEffect(() => {
    const request = pending.current
    if (!request) return
    if (createMenuOpen) {
      request.opened = true
      return
    }
    if (!request.opened) return
    pending.current = null
    request.resolve(request.chosen)
  }, [createMenuOpen])
  const request = useCallback((open: () => void) => new Promise<boolean>((resolve) => {
    pending.current?.resolve(false)
    pending.current = { resolve, opened: false, chosen: false }
    open()
  }), [])
  const chosen = useCallback(() => {
    if (pending.current) pending.current.chosen = true
  }, [])
  return { request, chosen }
}

export type RenameRequest = { node: WorkspaceTreeNode; value: string }
export type MoveRequest = { node: WorkspaceTreeNode; destinations: WorkspaceTreeNode[] }

type UseKitFileActionsOptions = Omit<DocumentFileFlows, 'node' | 'askName' | 'askFolder'> & {
  /** The tree's nodes, flat. */
  nodes: readonly WorkspaceTreeNode[]
  /** What the tree's Move to lists. */
  moveTargets: readonly WorkspaceTreeNode[]
}

/**
 * The workspace's flows for a document a kit edits (`KitFrame`'s `fileActions`): the tree's
 * rename, move, delete, and reveal, the sidebar's New, and the document's version history. A kit's request has no tree row to
 * edit in place, so Rename and Move to ask in a dialog (rename prefilled with the kit's
 * suggestion, Kit UI protocol UI-V5; Move to with the tree's destinations).
 */
export function useKitFileActions({ nodes, moveTargets, ...flows }: UseKitFileActionsOptions) {
  const [renaming, setRenaming] = useState<RenameRequest | null>(null)
  const [moving, setMoving] = useState<MoveRequest | null>(null)
  const answerName = useRef<((name: string | null) => void) | null>(null)
  const answerFolder = useRef<((choice: { target: WorkspaceTreeNode | null } | null) => void) | null>(null)
  const latest = useRef({ nodes, moveTargets, flows })
  latest.current = { nodes, moveTargets, flows }

  const askName = useCallback((node: WorkspaceTreeNode, suggested?: string) => new Promise<string | null>((resolve) => {
    answerName.current?.(null)
    answerName.current = resolve
    setRenaming({ node, value: suggested?.trim() || node.title })
  }), [])
  const askFolder = useCallback((node: WorkspaceTreeNode) => new Promise<{ target: WorkspaceTreeNode | null } | null>((resolve) => {
    answerFolder.current?.(null)
    answerFolder.current = resolve
    setMoving({ node, destinations: getMoveDestinations(node, latest.current.moveTargets) })
  }), [])

  const finishRename = useCallback((name: string | null) => {
    const answer = answerName.current
    answerName.current = null
    setRenaming(null)
    answer?.(name?.trim() || null)
  }, [])
  const finishMove = useCallback((choice: { target: WorkspaceTreeNode | null } | null) => {
    const answer = answerFolder.current
    answerFolder.current = null
    setMoving(null)
    answer?.(choice)
  }, [])

  // A request still open when the workspace goes away is cancelled.
  useEffect(() => () => {
    answerName.current?.(null)
    answerFolder.current?.(null)
  }, [])

  const actionsFor = useCallback((path: string) => documentFileActions(path, {
    node: (wanted) => latest.current.nodes.find((node) => node.path === wanted),
    askName,
    askFolder,
    newDocument: () => latest.current.flows.newDocument(),
    rename: (node, title) => latest.current.flows.rename(node, title),
    move: (node, target) => latest.current.flows.move(node, target),
    remove: (node) => latest.current.flows.remove(node),
    reveal: latest.current.flows.reveal ? (wanted) => latest.current.flows.reveal!(wanted) : undefined,
    history: latest.current.flows.history ? (wanted) => latest.current.flows.history!(wanted) : undefined,
  }), [askFolder, askName])

  return {
    actionsFor,
    renaming,
    setRenameValue: (value: string) => setRenaming((current) => (current ? { ...current, value } : current)),
    finishRename,
    moving,
    finishMove,
  }
}
