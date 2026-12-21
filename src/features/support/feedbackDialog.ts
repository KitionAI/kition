import i18next from 'i18next'
import { useSyncExternalStore } from 'react'
import { notify } from '@/lib/notify'
import { clearFeedbackDraft, readFeedbackDraft } from './lib/feedbackDraft'

/** A report as it went: its message and email. */
export type FeedbackReport = { message: string; email: string }

type FeedbackDialogState = {
  /** Whether the dialog shows. */
  open: boolean
  /** The report being sent: one at a time in a window, whichever opening of the dialog sent it. */
  sending: FeedbackReport | null
  /** Why the last send failed, while the dialog that can say it is open; '' otherwise. */
  failure: string
}

/**
 * The window's one feedback dialog: whether it shows, and the send in flight. One dialog serves
 * every way to it: Help › Send Feedback, Settings › Help & feedback and the command palette; the
 * shell mounts it (`FeedbackDialogHost`). The send lives here, not in the dialog, so that closing
 * and reopening the dialog while it runs neither sends the report twice nor loses its outcome.
 */
let state: FeedbackDialogState = { open: false, sending: null, failure: '' }
const listeners = new Set<() => void>()

function set(next: Partial<FeedbackDialogState>) {
  state = { ...state, ...next }
  for (const listener of listeners) listener()
}

export function openFeedbackDialog() {
  if (!state.open) set({ open: true })
}

export function closeFeedbackDialog() {
  if (state.open || state.failure) set({ open: false, failure: '' })
}

/** Forgets why the last send failed (the person changed the draft). */
export function clearFeedbackFailure() {
  if (state.failure) set({ failure: '' })
}

export function useFeedbackDialog(): FeedbackDialogState {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => state,
    () => state,
  )
}

/**
 * Sends `report` through `deliver`, unless a report is already on its way. Sent: a toast names the
 * ticket, and the draft is forgotten and the dialog closes only if the draft is still the report
 * that went (another window may have changed it meanwhile; the window's storage is shared). Failed:
 * the open dialog says why (`describe`), or, when it was closed meanwhile, a toast does.
 */
export async function sendFeedback(
  report: FeedbackReport,
  deliver: () => Promise<{ ticket_id: string }>,
  describe: (error: unknown) => string,
): Promise<void> {
  if (state.sending) return
  set({ sending: report, failure: '' })
  const t = (key: string, options?: Record<string, unknown>) => i18next.t(key, { ns: 'settings', ...options })
  try {
    const result = await deliver()
    const draft = readFeedbackDraft()
    const unchanged = draft.message === report.message && draft.email === report.email
    if (unchanged) clearFeedbackDraft()
    set(unchanged ? { sending: null, open: false, failure: '' } : { sending: null })
    notify.success(t('about.feedbackSuccessTitle'), { description: t('about.feedbackTicketId', { ticketId: result.ticket_id }) })
  } catch (error) {
    const reason = describe(error)
    if (state.open) {
      set({ sending: null, failure: reason })
    } else {
      set({ sending: null })
      notify.error(t('about.feedbackNotSent'), { description: reason })
    }
  }
}
