type Translate = (key: string, options?: Record<string, unknown>) => string

/** What sending did: the ticket the service gave, and how many of the draft's screenshots went with it. */
export type FeedbackOutcome = { ticketId: string; screenshots: number; attached: number }

/**
 * The toast after sending, saying exactly what happened: sent, its ticket, and each screenshot that
 * did not go with it and why (the feedback service takes text only).
 */
export function feedbackOutcomeToast(t: Translate, outcome: FeedbackOutcome): { title: string; description: string } {
  const left = Math.max(0, outcome.screenshots - outcome.attached)
  const parts: string[] = []
  if (left === 1) parts.push(t('about.feedbackNotAttachedOne'))
  if (left > 1) parts.push(t('about.feedbackNotAttachedMany', { count: left }))
  parts.push(t('about.feedbackTicketId', { ticketId: outcome.ticketId }))
  return { title: t('about.feedbackSuccessTitle'), description: parts.join(' ') }
}
