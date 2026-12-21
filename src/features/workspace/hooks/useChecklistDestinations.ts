import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { onChecklistGo } from '@/features/checklist/public'
import { canShowDocumentHistory, requestDocumentHistory } from '@/features/history/public'
import { whenKitDocumentMounted } from '@/features/kits/public'
import { fetchOnboardingManifest, onboardingPackFolder } from '@/features/onboarding/public'
import { checklistDestination, type ChecklistDocument } from '@/features/workspace/lib/checklistDestinations'
import { inferWorkspaceItemFormat, type WorkspaceTreeNode } from '@/features/workspace/lib/workspace'
import { notify } from '@/lib/notify'
import { desktopStateSnapshot, recordOpenedKind, type ChecklistItem } from '@/services/desktopState'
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

type Destinations = UseChecklistDestinationsOptions & { t: (key: string) => string }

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

/**
 * Shows the history of `path` once its editor is open (the history reads the open document);
 * false when it has none (its kit keeps no version history, or its editor did not open in time).
 */
async function showHistoryOf(path: string): Promise<boolean> {
  if (!canShowDocumentHistory(path)) await whenKitDocumentMounted(path)
  if (!canShowDocumentHistory(path)) return false
  requestDocumentHistory(path)
  return true
}

/** Takes the person where `item` is done in this workspace. */
async function goTo(item: ChecklistItem, { nodes, activePath, openDocument, openAgent, openNewMenu, t }: Destinations) {
  const documents = checklistDocuments(nodes)
  const destination = checklistDestination(item, {
    documents,
    samples: await sampleDocuments(),
    activePath,
    openedKinds: desktopStateSnapshot()?.onboarding.openedKinds ?? [],
    withHistory: documents.filter((document) => canShowDocumentHistory(document.path)).map((document) => document.path),
  })
  if (destination === null) return
  if (destination === 'newMenu') {
    openNewMenu()
    return
  }
  // The document in front is a kind the person has, also when it was not recorded as opened (the
  // file open at launch), so that the document of another kind opened now checks the item off.
  const inFront = documents.find((document) => document.path === activePath)
  if (item === 'secondKind' && inFront) await recordOpenedKind(inFront.kind)
  if (destination.path) await openDocument(destination.path)
  if (destination.then === 'agent') openAgent(destination.path)
  if (destination.then === 'history' && destination.path && !(await showHistoryOf(destination.path))) {
    notify.info(t('checklist.notices.noHistory'), { description: t('checklist.notices.noHistoryHint') })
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
  useEffect(() => onChecklistGo((item) => {
    if (item === 'commandPalette') return false
    void goTo(item, latest.current)
    return true
  }), [])
}
