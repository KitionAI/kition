import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { onChecklistGo } from '@/features/checklist/public'
import { canShowDocumentHistory, requestDocumentHistory } from '@/features/history/public'
import { mountedKitDocument, whenKitDocumentMounted } from '@/features/kits/public'
import { fetchOnboardingManifest } from '@/features/onboarding/public'
import { checklistDestination, checklistSamplePaths, type ChecklistDocument } from '@/features/workspace/lib/checklistDestinations'
import { inferWorkspaceItemFormat, type WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { notify } from '@/lib/notify'
import { desktopStateSnapshot, recordOpenedKind, refreshDesktopState, type ChecklistItem } from '@/services/desktopState'
import { kitForWorkspaceFormat } from '@/services/workspaceFormats'

type UseChecklistDestinationsOptions = {
  /** The workspace's root: a way there that began in another workspace is dropped. */
  rootPath: string
  /** The workspace tree, flat. */
  nodes: readonly WorkspaceTreeNode[]
  activePath: string
  openDocument: (path: string) => Promise<void>
  /** Opens AI Chat, with the document at `path` in its context when there is one. */
  openAgent: (path: string | null) => void
  openNewMenu: () => void
}

type Destinations = UseChecklistDestinationsOptions & { t: (key: string) => string }

/**
 * The workspace's documents a kit edits, each with that kit's name. A format a kit only views (it
 * opens in the read-only Viewer) is not offered: the person could not edit and save it there.
 */
function checklistDocuments(nodes: readonly WorkspaceTreeNode[]): ChecklistDocument[] {
  return nodes.flatMap((node) => {
    if (node.type !== 'file' || node.virtual) return []
    const kind = kitForWorkspaceFormat(node.format ?? inferWorkspaceItemFormat(node.path))?.name
    return kind ? [{ path: node.path, kind }] : []
  })
}

/** The documents a first run adds (the welcome note, then the first-run packs' files), as workspace paths. */
async function sampleDocuments(): Promise<string[]> {
  return checklistSamplePaths(await fetchOnboardingManifest().catch(() => null))
}

/**
 * Shows the history of `path` once its editor is open (the history reads the open document):
 * false when it has none (its kit keeps no version history, or its editor did not open in time),
 * `null` when the person left the workspace meanwhile.
 */
async function showHistoryOf(path: string, current: () => Destinations | null): Promise<boolean | null> {
  if (!canShowDocumentHistory(path)) await whenKitDocumentMounted(path)
  if (!current()) return null
  if (!canShowDocumentHistory(path)) return false
  requestDocumentHistory(path)
  return true
}

/**
 * Takes the person where `item` is done in this workspace. `current` answers the workspace as it is
 * now, or `null` once it is no longer the one the person picked the item in (another workspace
 * opened, or it closed): every step after a wait asks again, and stops there.
 */
async function goTo(item: ChecklistItem, current: () => Destinations | null) {
  // The kinds another window recorded count too.
  const [samples, state] = await Promise.all([sampleDocuments(), refreshDesktopState().catch(() => desktopStateSnapshot())])
  const at = current()
  if (!at) return
  const documents = checklistDocuments(at.nodes)
  const destination = checklistDestination(item, {
    documents,
    samples,
    activePath: at.activePath,
    openedKinds: state?.onboarding.openedKinds ?? [],
    withHistory: documents.filter((document) => canShowDocumentHistory(document.path)).map((document) => document.path),
  })
  if (destination === null) return
  // The document in front is a kind the person has, also when it was not recorded as opened (the
  // file open at launch), so that the document of another kind opened now, or made from the New
  // menu, checks the item off. Only when its editor opened it: not one its tab says could not open.
  const inFront = documents.find((document) => document.path === at.activePath)
  if (item === 'secondKind' && inFront && mountedKitDocument(inFront.path)) await recordOpenedKind(inFront.kind)
  const ready = current()
  if (!ready) return
  if (destination === 'newMenu') {
    ready.openNewMenu()
    return
  }
  if (destination.path) await ready.openDocument(destination.path)
  const opened = current()
  if (!opened) return
  if (destination.then === 'agent') opened.openAgent(destination.path)
  if (destination.then === 'history' && destination.path && (await showHistoryOf(destination.path, current)) === false) {
    notify.info(opened.t('checklist.notices.noHistory'), { description: opened.t('checklist.notices.noHistoryHint') })
  }
}

/**
 * Takes the person where a Getting Started item is done, when they pick it on the checklist: the
 * document to try it on (a sample Getting Started added, else the document in front or the first
 * one), its history, AI Chat with it, or the New menu in a workspace with no document. The command
 * palette is the window's (`src/app/Shell.tsx`).
 */
export function useChecklistDestinations(options: UseChecklistDestinationsOptions) {
  const { t } = useTranslation('workspace')
  const latest = useRef<Destinations>({ ...options, t })
  latest.current = { ...options, t }
  useEffect(() => {
    let live = true
    const stop = onChecklistGo((item) => {
      if (item === 'commandPalette') return false
      const root = latest.current.rootPath
      void goTo(item, () => (live && latest.current.rootPath === root ? latest.current : null))
      return true
    })
    return () => {
      live = false
      stop()
    }
  }, [])
}
