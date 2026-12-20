/**
 * The feedback dialog's draft, kept on this computer until it is sent: the message and the email
 * in the window's storage (they outlast a restart), the screenshots in memory (they outlast closing
 * the dialog, not the window).
 */

const KEY = 'kition:feedback:draft'

export type FeedbackScreenshot = {
  /** Unique within the draft. */
  id: string
  name: string
  type: string
  size: number
  /** A `data:` URL of the image, for its thumbnail. */
  url: string
}

export type FeedbackDraft = {
  message: string
  email: string
  screenshots: readonly FeedbackScreenshot[]
}

let screenshots: readonly FeedbackScreenshot[] = []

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
  return { message, email, screenshots }
}

/** Keeps `draft`; an empty message and email leave nothing in storage. */
export function writeFeedbackDraft(draft: FeedbackDraft) {
  screenshots = draft.screenshots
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
  screenshots = []
  try {
    window.localStorage.removeItem(KEY)
  } catch {
    // Nothing kept.
  }
}
