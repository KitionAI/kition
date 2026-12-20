import { useEffect, useRef } from 'react'
import { onChecklistGo } from '@/features/checklist/public'
import { canShowDocumentHistory, requestDocumentHistory } from '@/features/history/public'
import { whenKitDocumentMounted } from '@/features/kits/public'
import { fetchOnboardingManifest, onboardingPackFolder } from '@/features/onboarding/public'
import { checklistDestination, type ChecklistDocument } from '@/features/workspace/lib/checklistDestinations'
import { inferWorkspaceItemFormat, type WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { desktopStateSnapshot, type ChecklistItem } from '@/services/desktopState'
import { kitForWorkspaceFormat } from '@/services/workspaceFormats'

type UseChecklistDestinationsOptions = {
  /** The workspace tree, flat. */
  nodes: readonly WorkspaceTreeNode[]
  activePath: string
  openDocument: (path: string) => Promise<void>
  /** Opens AI Chat, with the document at `path` in its context when there is one. */
  openAgent: (path: string | null) => void
  openNewMenu: () => void
}

/** The workspace's documents a kit opens, each with that kit's name. */
function checklistDocuments(nodes: readonly WorkspaceTreeNode[]): ChecklistDocument[] {
  return nodes.flatMap((node) => {
    if (node.type !== 'file' || node.virtual) return []
    const kind = kitForWorkspaceFormat(node.format ?? inferWorkspaceItemFormat(node.path), { views: true })?.name
    return kind ? [{ path: node.path, kind }] : []
  })
}

/** The documents a first run adds (the welcome note, then the first-run packs' files), as workspace paths. */
async function sampleDocuments(): Promise<string[]> {
  const manifest = await fetchOnboardingManifest().catch(() => null)
  if (!manifest) return []
  const welcomeFolder = manifest.welcome.folder === undefined ? manifest.folder : manifest.welcome.folder.trim()
  const welcome = welcomeFolder ? `${welcomeFolder}/${manifest.welcome.filename}` : manifest.welcome.filename
  const packs = manifest.packs
    .filter((pack) => pack.firstRun)
    .flatMap((pack) => pack.files.map((file) => `${onboardingPackFolder(manifest, pack)}/${file.filename}`))
  return [welcome, ...packs]
}

/** Shows the history of `path` once its editor is open (the history reads the open document). */
async function showHistoryOf(path: string) {
  if (!canShowDocumentHistory(path)) await whenKitDocumentMounted(path)
  if (canShowDocumentHistory(path)) requestDocumentHistory(path)
}

/**
 * Takes the person where a Getting Started item is done, when they pick it on the checklist: the
 * document to try it on (a sample Getting Started added, else the document in front or the first
 * one), its history, AI Chat with it, or the New menu in a workspace with no document.
 */
export function useChecklistDestinations(options: UseChecklistDestinationsOptions) {
  const latest = useRef(options)
  latest.current = options
  useEffect(() => onChecklistGo((item: ChecklistItem) => {
    void (async () => {
      const { nodes, activePath, openDocument, openAgent, openNewMenu } = latest.current
      const destination = checklistDestination(item, {
        documents: checklistDocuments(nodes),
        samples: await sampleDocuments(),
        activePath,
        openedKinds: desktopStateSnapshot()?.onboarding.openedKinds ?? [],
      })
      if (destination === null) return
      if (destination === 'newMenu') {
        openNewMenu()
        return
      }
      if (destination.path) await openDocument(destination.path)
      if (destination.then === 'agent') openAgent(destination.path)
      if (destination.then === 'history' && destination.path) await showHistoryOf(destination.path)
    })()
  }), [])
}
