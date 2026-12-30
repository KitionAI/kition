import { useSyncExternalStore } from 'react'
import { recordChecklistItem } from '@/services/desktopState'
import { discardHeadlessDraft, openHeadlessDraftReview, useHeadlessDraft } from './headlessDrafts'
import { mountedKitDocument } from './kitConnections'
import { kitDraft, useKitDraft } from './kitDrafts'

/**
 * The agent's draft of a document as the AI Chat panel offers it (KHP A12, A14): the draft in the document's open
 * kit editor (`kitDrafts.ts`) or the one kept beside the file (`headlessDrafts.ts`). Reviewing and discarding are the
 * person's, from a click; never a model's.
 */

/** Whether the agent has a draft of `path` the person can review or discard now. */
export function useAgentDraft(path: string): boolean {
  const open = useKitDraft(path)
  const kept = useHeadlessDraft(path)
  return open.state !== 'none' || kept !== null
}

let reviewRequest: { path: string; seq: number } | null = null
const reviewListeners = new Set<() => void>()

/** Opens the review of the agent's draft of `path`: in its open editor, else the review of the kept draft. */
export function reviewAgentDraft(path: string) {
  if (mountedKitDocument(path) && kitDraft(path).state !== 'none') {
    reviewRequest = { path, seq: (reviewRequest?.seq ?? 0) + 1 }
    for (const listener of reviewListeners) listener()
    return
  }
  openHeadlessDraftReview(path)
}

function subscribeReview(listener: () => void) {
  reviewListeners.add(listener)
  return () => {
    reviewListeners.delete(listener)
  }
}

/** The latest review asked for `path` (its sequence number), for the open editor's draft controls. */
export function useAgentDraftReviewRequest(path: string): number {
  return useSyncExternalStore(subscribeReview, () => (reviewRequest?.path === path ? reviewRequest.seq : 0), () => 0)
}

/**
 * Discards the agent's draft of `path` as the person asked: the one in its open editor, else the kept one. `stale` when
 * the agent changed the kept one since it was listed: it stays, and its review opens for the person to decide on it.
 */
export async function discardAgentDraft(path: string): Promise<'discarded' | 'stale'> {
  const open = mountedKitDocument(path)
  if (open && kitDraft(path).state !== 'none') await open.connection.draft.discard()
  else if ((await discardHeadlessDraft(path)) === 'stale') {
    openHeadlessDraftReview(path)
    return 'stale'
  }
  // The person undid the agent's change (Getting Started, kept on this computer only).
  void recordChecklistItem('agentChange')
  return 'discarded'
}
