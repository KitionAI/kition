type Translate = (key: string, options?: Record<string, unknown>) => string

/**
 * Why a report was not sent, in plain words. The desktop shell and the web path start a failure
 * with what happened (`src-tauri/src/feedback.rs`, `submitFeedbackReport`): `timeout: …`,
 * `network: …`, `status <code>: <the service's reason>` or `invalid: …` (a success without a
 * ticket); anything else is named as it came.
 */
export function describeFeedbackFailure(t: Translate, error: unknown, online = typeof navigator === 'undefined' || navigator.onLine): string {
  const message = (error instanceof Error ? error.message : String(error ?? '')).trim()
  if (!online) return t('about.feedbackFailedOffline')
  if (message.startsWith('timeout:')) return t('about.feedbackFailedTimeout')
  if (message.startsWith('network:')) return t('about.feedbackFailedUnreachable')
  if (message.startsWith('invalid:')) return t('about.feedbackFailedInvalid')
  const status = /^status (\d{3}):\s*(.*)$/s.exec(message)
  if (status) {
    const code = Number(status[1])
    const reason = status[2]?.trim() ?? ''
    if (code === 429) return t('about.feedbackFailedTooMany')
    if (code >= 500) return t('about.feedbackFailedServer', { status: code })
    return reason
      ? t('about.feedbackFailedRefused', { status: code, reason })
      : t('about.feedbackFailedRefusedNoReason', { status: code })
  }
  return message ? t('about.feedbackFailedOther', { reason: message }) : t('about.feedbackFailedUnknown')
}
