/**
 * Where the feedback dialog's draft is kept on this computer: one draft per person, in the
 * window's storage, so that it outlasts a restart. Each signed-in account has its own (`user:<id>`)
 * and so does the window without one (`anonymous`): a person who signs in on the same computer
 * never sees another person's message or email. The draft in use lives in the dialog's store
 * (`feedbackDialog.ts`); this is its copy on disk, kept as well as the storage allows.
 */

/** Whose draft: a signed-in account (`user:<id>`) or the window without one. */
export type FeedbackDraftOwner = `user:${string}` | 'anonymous'

/** The message, and the email: `null` until the person sets one (the account's email is shown then). */
export type FeedbackDraft = {
  message: string
  email: string | null
}

export const EMPTY_FEEDBACK_DRAFT: FeedbackDraft = { message: '', email: null }

const PREFIX = 'kition:feedback:draft:'

/** The draft owner of the account `userId`, or of the window without an account. */
export function feedbackDraftOwner(userId: number | string | null | undefined): FeedbackDraftOwner {
  return userId === null || userId === undefined || userId === '' ? 'anonymous' : `user:${userId}`
}

/** The storage key of `owner`'s draft. */
export function feedbackDraftKey(owner: FeedbackDraftOwner) {
  return `${PREFIX}${owner}`
}

/** A stored draft, read back; an unreadable or missing one is an empty draft. */
export function parseFeedbackDraft(raw: string | null): FeedbackDraft {
  try {
    const stored: unknown = JSON.parse(raw ?? 'null')
    if (!stored || typeof stored !== 'object') return EMPTY_FEEDBACK_DRAFT
    const draft = stored as Record<string, unknown>
    return {
      message: typeof draft.message === 'string' ? draft.message : '',
      email: typeof draft.email === 'string' ? draft.email : null,
    }
  } catch {
    return EMPTY_FEEDBACK_DRAFT
  }
}

/** `owner`'s draft as it was left. */
export function loadFeedbackDraft(owner: FeedbackDraftOwner): FeedbackDraft {
  try {
    return parseFeedbackDraft(window.localStorage.getItem(feedbackDraftKey(owner)))
  } catch {
    return EMPTY_FEEDBACK_DRAFT
  }
}

/**
 * Keeps `owner`'s `draft` (an empty one leaves nothing); answers whether this computer kept it
 * (storage may be full or off).
 */
export function storeFeedbackDraft(owner: FeedbackDraftOwner, draft: FeedbackDraft): boolean {
  try {
    if (draft.message || draft.email !== null) {
      window.localStorage.setItem(feedbackDraftKey(owner), JSON.stringify(draft.email === null ? { message: draft.message } : draft))
    } else {
      window.localStorage.removeItem(feedbackDraftKey(owner))
    }
    return true
  } catch {
    return false
  }
}
