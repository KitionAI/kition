import { useSyncExternalStore } from 'react'
import { discardKitDraft, kitDraftRefusal, listKitDrafts, mergeKitDraft, type KitsDraftComparison, type KitsHeadlessDraft } from '@/api/kits'
import { mountedKitDocument } from './kitConnections'
import { KITION_KIT_HOST } from './kitionHost'

/**
 * The drafts an agent keeps beside workspace files over `kition-kits-mcp --drafts` (KHP
 * A27), by workspace path, as the runtime lists them. Unlike a draft in an open kit editor
 * (`kitDrafts.ts`), these live on disk, made by an agent outside Kition; the person reviews,
 * merges, or discards them here (A14). Kition watches the list while the workspace is shown.
 */
let drafts = new Map<string, KitsHeadlessDraft>()
let reviewing: string | null = null
let workspace = ''
let requested = 0
let settled = 0
/** The drafts known were listed before this watch began: one may be gone since, or the workspace was another meanwhile. */
let earlier = false
const listeners = new Set<() => void>()
/** How often the list is read again while it is watched. */
const POLL_MS = 5_000

function emit() {
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function sameDrafts(next: Map<string, KitsHeadlessDraft>) {
  if (next.size !== drafts.size) return false
  for (const [path, draft] of next) {
    const known = drafts.get(path)
    if (!known || known.version !== draft.version || known.created !== draft.created || known.updated !== draft.updated || known.state !== draft.state || known.stale !== draft.stale) return false
  }
  return true
}

/** Focus and polling can overlap. A list that fails removes no draft, except those known from before this watch. */
export async function refreshHeadlessDrafts() {
  const request = ++requested
  const listed: KitsHeadlessDraft[] | null = await listKitDrafts().catch(() => null)
  if (request < settled) return
  settled = request
  if (!listed && earlier) forgetDrafts()
  earlier = false
  if (!listed) return
  const next = new Map(listed.map((draft) => [draft.path, draft]))
  if (reviewing && !next.has(reviewing)) reviewing = null
  if (sameDrafts(next)) return
  drafts = next
  emit()
}

let watchers = 0
let stopWatching: (() => void) | null = null

/** Watches the list while something shows it (the workspace sidebar); answers the stop. */
export function watchHeadlessDrafts(root: string) {
  if (workspace !== root) {
    workspace = root
    clearDrafts()
  }
  watchers += 1
  if (watchers === 1) {
    earlier = true
    settled = ++requested
    void refreshHeadlessDrafts()
    const timer = window.setInterval(() => void refreshHeadlessDrafts(), POLL_MS)
    const onFocus = () => void refreshHeadlessDrafts()
    window.addEventListener('focus', onFocus)
    stopWatching = () => {
      window.clearInterval(timer)
      window.removeEventListener('focus', onFocus)
    }
  }
  return () => {
    watchers -= 1
    if (watchers === 0) {
      stopWatching?.()
      stopWatching = null
    }
  }
}

/** The headless draft of `path`, following the list. */
export function useHeadlessDraft(path: string | null): KitsHeadlessDraft | null {
  return useSyncExternalStore(
    subscribe,
    () => (path ? (drafts.get(path) ?? null) : null),
    () => null,
  )
}

/** The path whose draft the person is reviewing, if any. */
export function useHeadlessDraftReview(): string | null {
  return useSyncExternalStore(subscribe, () => reviewing, () => null)
}

export function openHeadlessDraftReview(path: string) {
  reviewing = path
  emit()
}

/** Closes the review of `path`; another one the person opened meanwhile stays. */
export function closeHeadlessDraftReview(path: string) {
  if (reviewing !== path) return
  reviewing = null
  emit()
}

/**
 * What a merge did: `merged`; `stale` when the file or its comments changed since the draft forked
 * (merging would drop those edits; the person may merge with `overwrite`, naming the `versions` of
 * the comparison they reviewed) or, with `overwrite`, since that comparison, and when the agent changed the draft since
 * that comparison; `dirty` when the file is open in a kit
 * editor with unsaved edits, which a merge never replaces (standard H6). `kept`: the file is merged and
 * the draft stays, for something of it, such as its comments, is only there; the runtime says what.
 */
export type HeadlessDraftMerge = 'merged' | 'stale' | 'dirty' | { kept: string }

/** Merges the draft of `path` as the person's decision on `reviewed`; an open, clean kit editor reloads the file. */
export async function mergeHeadlessDraft(path: string, overwrite = false, reviewed?: Pick<KitsDraftComparison, 'version' | 'versions'>): Promise<HeadlessDraftMerge> {
  const open = mountedKitDocument(path)
  if (open && (await open.connection.state()).dirty) return 'dirty'
  const decided = drafts.get(path)
  let kept: string | null = null
  try {
    const answer = await mergeKitDraft(path, overwrite, overwrite ? reviewed?.versions : undefined, reviewed?.version ?? undefined)
    if (answer.draftKept || answer.warnings?.length) kept = (answer.warnings ?? []).join(' ')
  } catch (error) {
    if (kitDraftRefusal(error) === 'stale') return 'stale'
    throw error
  }
  if (kept === null) forgetDraft(path, decided)
  if (open) {
    const stamp = await KITION_KIT_HOST.stamp(path)
    if (stamp) open.connection.fileChanged(stamp)
  }
  await refreshHeadlessDrafts()
  return kept === null ? 'merged' : { kept }
}

/** Discards the draft of `path`, at the `version` the person reviewed, else the one listed (`stale` when the agent changed it since); the file stays as it is. */
export async function discardHeadlessDraft(path: string, version: string | null | undefined = drafts.get(path)?.version): Promise<'discarded' | 'stale'> {
  const decided = drafts.get(path)
  try {
    await discardKitDraft(path, version ?? undefined)
  } catch (error) {
    if (kitDraftRefusal(error) === 'stale') return 'stale'
    throw error
  }
  forgetDraft(path, decided)
  await refreshHeadlessDrafts()
  return 'discarded'
}

/**
 * The runtime removed the draft of `path`, `decided` as it was listed then: it is gone here too, with its review, even
 * when the next list fails, and a list still on its way does not bring it back. One the agent made since stays.
 */
function forgetDraft(path: string, decided: KitsHeadlessDraft | undefined) {
  if (drafts.get(path)?.created !== decided?.created) return
  settled = ++requested
  drafts = new Map([...drafts].filter(([known]) => known !== path))
  if (reviewing === path) reviewing = null
  emit()
}

function forgetDrafts() {
  drafts = new Map()
  reviewing = null
  emit()
}

function clearDrafts() {
  // Ignore any reply still on its way from the previous workspace.
  settled = ++requested
  forgetDrafts()
}

/** Forgets every draft (tests). */
export function resetHeadlessDraftsForTest() {
  workspace = ''
  earlier = false
  clearDrafts()
}
