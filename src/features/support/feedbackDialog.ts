import i18next from 'i18next'
import { useSyncExternalStore } from 'react'
import { notify } from '@/lib/notify'
import {
  EMPTY_FEEDBACK_DRAFT,
  feedbackDraftKey,
  loadFeedbackDraft,
  parseFeedbackDraft,
  storeFeedbackDraft,
  type FeedbackDraft,
  type FeedbackDraftOwner,
} from './lib/feedbackDraft'

/** A report as it went: the draft it was made of, and what was sent. */
export type FeedbackReport = { draft: FeedbackDraft; message: string; email: string }

type FeedbackDialogState = {
  /** Whether the dialog shows. */
  open: boolean
  /** Whose draft the dialog shows: the signed-in account, or the window without one. */
  owner: FeedbackDraftOwner
  /** The owner's draft: the one in use, whether or not this computer could keep it. */
  draft: FeedbackDraft
  /** Whether this computer kept the last change of the draft (storage may be full or off). */
  draftKept: boolean
  /** The report each owner is sending: one at a time, whichever opening of the dialog sent it. */
  sending: Readonly<Partial<Record<FeedbackDraftOwner, FeedbackReport>>>
  /** Why the owner's last send failed, while the dialog that can say it is open; '' otherwise. */
  failure: string
}

/**
 * The window's one feedback dialog: whether it shows, whose draft it holds, the draft, and the
 * sends in flight. One dialog serves every way to it: Help › Send Feedback, Settings › Help &
 * feedback and the command palette; the shell mounts it (`FeedbackDialogHost`). The draft lives
 * here and is copied to this computer's storage as well as it allows (`feedbackDraft.ts`); another
 * window's change of the same draft comes back through the storage event. The send lives here, not
 * in the dialog, so that closing and reopening the dialog while it runs neither sends the report
 * twice nor loses its outcome.
 */
let state: FeedbackDialogState = {
  open: false,
  owner: 'anonymous',
  draft: EMPTY_FEEDBACK_DRAFT,
  draftKept: true,
  sending: {},
  failure: '',
}
let loaded = false
const listeners = new Set<() => void>()

function set(next: Partial<FeedbackDialogState>) {
  state = { ...state, ...next }
  for (const listener of listeners) listener()
}

function sameDraft(a: FeedbackDraft, b: FeedbackDraft) {
  return a.message === b.message && a.email === b.email
}

/** Another window changed or forgot the draft of the owner this window shows. */
function onStorage(event: StorageEvent) {
  if (event.key !== null && event.key !== feedbackDraftKey(state.owner)) return
  const draft = event.key === null ? EMPTY_FEEDBACK_DRAFT : parseFeedbackDraft(event.newValue)
  if (!sameDraft(draft, state.draft)) set({ draft })
}

function subscribe(listener: () => void) {
  if (listeners.size === 0) window.addEventListener('storage', onStorage)
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
    if (listeners.size === 0) window.removeEventListener('storage', onStorage)
  }
}

export function openFeedbackDialog() {
  if (!state.open) set({ open: true })
}

export function closeFeedbackDialog() {
  if (state.open || state.failure) set({ open: false, failure: '' })
}

/** Shows `owner`'s draft: the account signed in now, or the window without one. */
export function setFeedbackOwner(owner: FeedbackDraftOwner) {
  if (loaded && owner === state.owner) return
  loaded = true
  set({ owner, draft: loadFeedbackDraft(owner), draftKept: true, failure: '' })
}

/** Changes the draft shown; the person's change forgets why the last send failed. */
export function updateFeedbackDraft(change: Partial<FeedbackDraft>) {
  const draft = { ...state.draft, ...change }
  set({ draft, draftKept: storeFeedbackDraft(state.owner, draft), failure: '' })
}

/** Forgets `owner`'s draft, in this window and on this computer (the person signed out). */
export function forgetFeedbackDraft(owner: FeedbackDraftOwner) {
  storeFeedbackDraft(owner, EMPTY_FEEDBACK_DRAFT)
  if (owner === state.owner) set({ draft: EMPTY_FEEDBACK_DRAFT, draftKept: true, failure: '' })
}

export function useFeedbackDialog(): FeedbackDialogState {
  return useSyncExternalStore(subscribe, () => state, () => state)
}

/**
 * Sends `report` of the owner shown now through `deliver`, unless that owner's report is already on
 * its way. Sent: a toast names the ticket, and the draft is forgotten and the dialog closes only if
 * the owner's draft is still the one that went (another window may have changed it meanwhile).
 * Failed: the open dialog of the same owner says why (`describe`); otherwise a toast does.
 */
export async function sendFeedback(
  report: FeedbackReport,
  deliver: () => Promise<{ ticket_id: string }>,
  describe: (error: unknown) => string,
): Promise<void> {
  const owner = state.owner
  if (state.sending[owner]) return
  set({ sending: { ...state.sending, [owner]: report }, failure: '' })
  const done = () => {
    const sending = { ...state.sending }
    delete sending[owner]
    return sending
  }
  const t = (key: string, options?: Record<string, unknown>) => i18next.t(key, { ns: 'settings', ...options })
  try {
    const result = await deliver()
    const shown = owner === state.owner
    const draft = shown ? state.draft : loadFeedbackDraft(owner)
    const unchanged = sameDraft(draft, report.draft)
    if (unchanged) storeFeedbackDraft(owner, EMPTY_FEEDBACK_DRAFT)
    set(unchanged && shown
      ? { sending: done(), draft: EMPTY_FEEDBACK_DRAFT, draftKept: true, open: false, failure: '' }
      : { sending: done() })
    notify.success(t('about.feedbackSuccessTitle'), { description: t('about.feedbackTicketId', { ticketId: result.ticket_id }) })
  } catch (error) {
    const reason = describe(error)
    if (state.open && owner === state.owner) {
      set({ sending: done(), failure: reason })
    } else {
      set({ sending: done() })
      notify.error(t('about.feedbackNotSent'), { description: reason })
    }
  }
}
