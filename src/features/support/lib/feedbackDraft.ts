/**
 * The feedback dialog's draft, kept on this computer until it is sent: the message and the email
 * in the window's storage (they outlast a restart).
 */

const KEY = 'kition:feedback:draft'

export type FeedbackDraft = {
  message: string
  email: string
}

/** The draft as it was left; an empty one when there is none. */
export function readFeedbackDraft(): FeedbackDraft {
  let message = ''
  let email = ''
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(KEY) ?? 'null')
    if (stored && typeof stored === 'object') {
      const draft = stored as Record<string, unknown>
      if (typeof draft.message === 'string') message = draft.message
      if (typeof draft.email === 'string') email = draft.email
    }
  } catch {
    // An unreadable draft is no draft.
  }
  return { message, email }
}

/** Keeps `draft`; an empty message and email leave nothing in storage. */
export function writeFeedbackDraft(draft: FeedbackDraft) {
  try {
    if (draft.message || draft.email) {
      window.localStorage.setItem(KEY, JSON.stringify({ message: draft.message, email: draft.email }))
    } else {
      window.localStorage.removeItem(KEY)
    }
  } catch {
    // Storage is full or off: the draft lives as long as the dialog.
  }
}

/** Forgets the draft (it was sent). */
export function clearFeedbackDraft() {
  try {
    window.localStorage.removeItem(KEY)
  } catch {
    // Nothing kept.
  }
}
