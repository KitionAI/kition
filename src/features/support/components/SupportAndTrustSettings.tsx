import { useState } from 'react'
import { ClipboardCheckIcon as ClipboardCheck, LifeBuoyIcon as LifeBuoy, MessageSquareTextIcon as MessageSquareText, ScaleIcon as Scale, ShieldCheckIcon as ShieldCheck } from '@kition/tessera/icons/react'

import { Button } from '@kition/tessera/ui'
import { useKitionAccount } from '@/features/account/hooks/useKitionAccount'
import { KITION_PRIVACY_URL, KITION_SUPPORT_URL, KITION_TERMS_URL } from '@/features/account/lib/accountLinks'
import { FeedbackForm } from '@/features/support/components/FeedbackForm'
import {
  collectSupportDiagnostics,
  copyTextToClipboard,
  formatSupportDiagnostics,
} from '@/features/support/lib/supportDiagnostics'
import { SettingsGroup, SettingsRow } from '@/features/settings/public'
import { useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'
import type { UpdateState } from '@/services/desktopUpdates'

const KITION_CONTACT_SUPPORT_URL = `${KITION_SUPPORT_URL}?subject=Kition%20Support`

/** The parts a settings page shows: help (support, feedback), privacy (diagnostics, the policy), legal (the terms). */
type SupportPart = 'help' | 'privacy' | 'legal'
const allParts: readonly SupportPart[] = ['help', 'privacy', 'legal']

export function SupportAndTrustSettings({
  appVersion,
  appCommit,
  buildIdentity,
  builtAt,
  updateState,
  parts = allParts,
}: {
  parts?: readonly SupportPart[]
  appVersion: string
  appCommit: string
  buildIdentity: string
  builtAt: string
  updateState: UpdateState
}) {
  const { t } = useTranslation('settings')
  const account = useKitionAccount()
  const [copying, setCopying] = useState(false)
  const [feedback, setFeedback] = useState('')
  const [feedbackOpen, setFeedbackOpen] = useState(false)

  async function copyDiagnostics() {
    setCopying(true)
    setFeedback('')
    try {
      const snapshot = await collectSupportDiagnostics({
        appVersion,
        appCommit,
        buildIdentity,
        builtAt,
        accountState: account.state.status,
        updateState,
      })
      await copyTextToClipboard(formatSupportDiagnostics(snapshot))
      setFeedback(t('about.diagnosticsCopied'))
    } catch {
      setFeedback(t('about.diagnosticsCopyFailed'))
    } finally {
      setCopying(false)
    }
  }

  function openSupport(url: string) {
    void openExternalURL(url)
  }

  function openFeedback() {
    setFeedbackOpen(true)
  }

  return (
    <>
      {parts.includes('help') ? (
        <SettingsGroup title={t('about.supportSection')}>
          <SettingsRow title={t('about.contactSupport')} description={t('about.contactSupportDescription')}>
            <Button size="md" variant="secondary" onClick={() => openSupport(KITION_CONTACT_SUPPORT_URL)}>
              <LifeBuoy className="size-4" />
              {t('about.contactSupportAction')}
            </Button>
          </SettingsRow>
          <SettingsRow title={t('about.sendFeedback')} description={t('about.sendFeedbackDescription')}>
            <Button size="md"
              variant="secondary"
              onClick={openFeedback}
              aria-expanded={feedbackOpen}
              data-testid="open-feedback-form"
            >
              <MessageSquareText className="size-4" />
              {t('about.sendFeedbackAction')}
            </Button>
          </SettingsRow>
          {feedbackOpen ? (
            <FeedbackForm
              accessToken={account.state.session?.access_token}
              initialEmail={account.state.session?.user_email}
              onClose={() => setFeedbackOpen(false)}
            />
          ) : null}
        </SettingsGroup>
      ) : null}
      {parts.includes('privacy') ? (
        <SettingsGroup title={t('privacy.dataSection')}>
          <SettingsRow title={t('about.copyDiagnostics')} description={t('about.copyDiagnosticsDescription')}>
            <Button size="md" variant="secondary" onClick={() => void copyDiagnostics()} disabled={copying} data-testid="copy-support-diagnostics">
              <ClipboardCheck className="size-4" />
              {copying ? t('about.copyingDiagnostics') : t('about.copyDiagnosticsAction')}
            </Button>
          </SettingsRow>
          {feedback ? <div className="settings-feedback" role="status" data-testid="support-diagnostics-feedback">{feedback}</div> : null}
          <SettingsRow title={t('about.privacyPolicy')} description={t('about.privacyPolicyDescription')}>
            <Button size="md" variant="secondary" onClick={() => void openExternalURL(KITION_PRIVACY_URL)}>
              <ShieldCheck className="size-4" />
              {t('about.openPrivacy')}
            </Button>
          </SettingsRow>
        </SettingsGroup>
      ) : null}
      {parts.includes('legal') ? (
        <SettingsGroup>
          <SettingsRow title={t('about.termsOfService')} description={t('about.termsOfServiceDescription')}>
            <Button size="md" variant="secondary" onClick={() => void openExternalURL(KITION_TERMS_URL)}>
              <Scale className="size-4" />
              {t('about.openTerms')}
            </Button>
          </SettingsRow>
        </SettingsGroup>
      ) : null}
    </>
  )
}
