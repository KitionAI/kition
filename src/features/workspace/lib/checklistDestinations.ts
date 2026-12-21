import { onboardingPackFolder } from '@/features/onboarding/public'
import type { ChecklistItem } from '@/services/desktopState'

/** A workspace file a kit opens, and that kit's name (the kind of document). */
export type ChecklistDocument = { path: string; kind: string }

/**
 * Where a Getting Started item takes the person: a document to open (with, then, its history or AI
 * Chat), AI Chat alone, or the New menu when the workspace has no document to try it on. `null`:
 * nothing in the workspace (the command palette is the window's).
 */
export type ChecklistDestination =
  | { path: string; then?: 'history' | 'agent' }
  | { path: null; then: 'agent' }
  | 'newMenu'
  | null

/** What the workspace offers the checklist's links. */
export type ChecklistDestinationContext = {
  /** The workspace's documents, in the tree's order. */
  documents: readonly ChecklistDocument[]
  /** The sample documents Getting Started added (the welcome note first), in the order to offer them. */
  samples: readonly string[]
  /** The document in front, if any. */
  activePath: string
  /** The kinds of document the person opened so far. */
  openedKinds: readonly string[]
  /** The documents whose version history shows now (open in an editor that keeps one). */
  withHistory: readonly string[]
}

/** The samples first (those in the workspace), then every other document in the tree's order. */
function offered({ documents, samples }: ChecklistDestinationContext): ChecklistDocument[] {
  const byPath = new Map(documents.map((document) => [document.path, document]))
  const first = samples.flatMap((path) => byPath.get(path) ?? [])
  const shown = new Set(first.map((document) => document.path))
  return [...first, ...documents.filter((document) => !shown.has(document.path))]
}

/** Where checklist item `item` takes the person in this workspace. */
export function checklistDestination(item: ChecklistItem, context: ChecklistDestinationContext): ChecklistDestination {
  const documents = offered(context)
  const active = documents.find((document) => document.path === context.activePath)
  // The document to practise on: the one in front, else the first sample (or the first document).
  const practice = active ?? documents[0]
  switch (item) {
    case 'openFile':
    case 'editAndSave':
      return practice ? { path: practice.path } : 'newMenu'
    case 'history': {
      // A document whose history shows now, the one in front first; else the one to practise on.
      const shows = new Set(context.withHistory)
      const shown = active && shows.has(active.path) ? active : documents.find((document) => shows.has(document.path))
      const target = shown ?? practice
      return target ? { path: target.path, then: 'history' } : 'newMenu'
    }
    case 'agentChange':
      return practice ? { path: practice.path, then: 'agent' } : { path: null, then: 'agent' }
    case 'secondKind': {
      const opened = new Set(context.openedKinds)
      if (active) opened.add(active.kind)
      const other = documents.find((document) => !opened.has(document.kind))
      return other ? { path: other.path } : 'newMenu'
    }
    case 'commandPalette':
      return null
  }
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)
const filename = (value: unknown) => (typeof value === 'string' && value.trim() ? value.trim() : null)

/**
 * The documents a first run adds, as workspace paths: the welcome note, then the files of the
 * first-run packs. Read from the onboarding manifest as it is, so that a broken or missing part
 * names nothing (the checklist then offers the workspace's own documents).
 */
export function checklistSamplePaths(manifest: unknown): string[] {
  if (!isRecord(manifest)) return []
  const folder = typeof manifest.folder === 'string' ? manifest.folder : ''
  const paths: string[] = []
  const welcome = isRecord(manifest.welcome) ? manifest.welcome : null
  const welcomeName = filename(welcome?.filename)
  if (welcome && welcomeName) {
    const welcomeFolder = welcome.folder === undefined ? folder : typeof welcome.folder === 'string' ? welcome.folder.trim() : null
    if (welcomeFolder !== null) paths.push(welcomeFolder ? `${welcomeFolder}/${welcomeName}` : welcomeName)
  }
  for (const pack of Array.isArray(manifest.packs) ? manifest.packs : []) {
    const packFolder = isRecord(pack) && pack.firstRun === true ? filename(pack.folder) : null
    if (!packFolder || !isRecord(pack) || !Array.isArray(pack.files)) continue
    for (const file of pack.files) {
      const name = isRecord(file) ? filename(file.filename) : null
      if (name) paths.push(`${onboardingPackFolder({ folder }, { folder: packFolder })}/${name}`)
    }
  }
  return paths
}
