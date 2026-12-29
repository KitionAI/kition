/** How long a request waits for a message box that is still coming: the panel opening, its chat being made. */
const REQUEST_WAIT_MS = 5_000

export const COMPOSER_FOCUS_EVENT = 'kition:agent:focus-composer'

let requestedAt: number | null = null

/** Puts the caret in AI Chat's message box: now when it is there, else as soon as it is shown. */
export function focusAgentComposer() {
  requestedAt = Date.now()
  window.dispatchEvent(new CustomEvent(COMPOSER_FOCUS_EVENT))
}

/** Whether a request for the focus is waiting; asking takes it, so one request focuses one box. */
export function takeComposerFocusRequest() {
  const waiting = requestedAt !== null && Date.now() - requestedAt < REQUEST_WAIT_MS
  requestedAt = null
  return waiting
}
