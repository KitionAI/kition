import { useState, type FormEvent } from 'react'
import { LoaderCircleIcon as LoaderCircle } from '@kition/tessera/icons/react'
import { Button, Modal, ModalContent, ModalDescription, ModalFooter, ModalHeader, ModalTitle, TextInput, Textarea } from '@kition/tessera/ui'

import { useKitionAccount } from '@/features/account/public'
import { useTranslation } from '@/i18n'
import { useDelayedFlag } from '@/lib/useDelayedFlag'
import { submitFeedbackReport } from '@/services/desktop'
import { clearFeedbackFailure, closeFeedbackDialog, sendFeedback, useFeedbackDialog } from '../feedbackDialog'
import { readFeedbackDraft, writeFeedbackDraft, type FeedbackDraft } from '../lib/feedbackDraft'
import { describeFeedbackFailure } from '../lib/feedbackFailure'

const MIN_FEEDBACK_LENGTH = 10
const MAX_FEEDBACK_LENGTH = 500
/** A send is a network call that may pass 1 s: its spinner shows once it has run 200 ms. */
const SPINNER_DELAY_MS = 200

/**
 * The feedback dialog: a message and an optional email. The draft stays on this computer until it
 * is sent (`feedbackDraft.ts`). The send is the window's (`sendFeedback`): Submit stays disabled
 * while one is on its way, also after the dialog is closed and opened again; a failed send keeps
 * the dialog and the draft and says what happened; a sent one closes it, and a toast names the
 * ticket. The feedback service takes text only, so the dialog takes no screenshots.
 */
function FeedbackDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation('settings')
  const account = useKitionAccount()
  const session = account.state.session
  const { sending, failure } = useFeedbackDialog()
  const [draft, setDraft] = useState<FeedbackDraft>(() => {
    const kept = readFeedbackDraft()
    return { ...kept, email: kept.email || session?.user_email || '' }
  })
  const submitting = sending !== null
  const showSpinner = useDelayedFlag(submitting, SPINNER_DELAY_MS)

  const messageLength = Array.from(draft.message.trim()).length
  const canSubmit = messageLength >= MIN_FEEDBACK_LENGTH && messageLength <= MAX_FEEDBACK_LENGTH

  function update(next: Partial<FeedbackDraft>) {
    setDraft((current) => {
      const merged = { ...current, ...next }
      writeFeedbackDraft(merged)
      return merged
    })
    clearFeedbackFailure()
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!canSubmit || submitting) return
    // The draft as it goes is the draft kept: the send forgets it only if it is still this one.
    writeFeedbackDraft(draft)
    void sendFeedback(
      { message: draft.message, email: draft.email },
      () => submitFeedbackReport({
        description: draft.message.trim(),
        contact_email: draft.email.trim(),
        access_token: session?.access_token,
      }),
      (error) => describeFeedbackFailure(t, error),
    )
  }

  return (
    <Modal open onOpenChange={(open) => (open ? undefined : onClose())}>
      <ModalContent size="md" className="gap-0 p-0" data-testid="feedback-dialog">
        <form data-testid="feedback-form" onSubmit={submit}>
          <ModalHeader className="space-y-2 border-b px-5 py-4">
            <ModalTitle>{t('about.feedbackFormTitle')}</ModalTitle>
            <ModalDescription>{t('about.feedbackFormDescription')}</ModalDescription>
          </ModalHeader>
          <div className="space-y-4 px-5 py-4">
            <label className="block space-y-2 text-sm font-medium text-foreground">
              <span>{t('about.feedbackMessageLabel')}</span>
              <Textarea
                value={draft.message}
                onChange={(event) => update({ message: event.target.value })}
                maxLength={MAX_FEEDBACK_LENGTH}
                rows={6}
                autoFocus
                disabled={submitting}
                placeholder={t('about.feedbackMessagePlaceholder')}
                data-testid="feedback-message"
              />
              <span className="flex items-center justify-between gap-3 text-xs font-normal text-muted-foreground">
                <span>{t('about.feedbackMessageHint', { min: MIN_FEEDBACK_LENGTH })}</span>
                <span>{t('about.feedbackCharacterCount', { count: messageLength, max: MAX_FEEDBACK_LENGTH })}</span>
              </span>
            </label>

            <label className="block space-y-2 text-sm font-medium text-foreground">
              <span>{t('about.feedbackEmailLabel')}</span>
              <TextInput
                size="lg"
                type="email"
                value={draft.email}
                onChange={(event) => update({ email: event.target.value })}
                maxLength={254}
                disabled={submitting}
                placeholder={t('about.feedbackEmailPlaceholder')}
                data-testid="feedback-email"
              />
            </label>

            <p className="rounded-lg border border-border/60 bg-muted/40 px-3 py-2 text-xs leading-5 text-muted-foreground">
              {t('about.feedbackPrivacyNote')} {t('about.feedbackDraftKept')}
            </p>

            {failure ? <div className="settings-feedback" role="alert">{failure}</div> : null}
          </div>
          <ModalFooter className="border-t px-5 py-4">
            <Button size="md" type="button" variant="ghost" onClick={onClose}>
              {t('about.feedbackCancel')}
            </Button>
            <Button size="md" variant="primary" type="submit" disabled={!canSubmit || submitting} data-testid="feedback-submit">
              {showSpinner ? <LoaderCircle className="size-4 animate-spin" aria-hidden="true" /> : null}
              {showSpinner ? t('about.feedbackSubmitting') : t('about.feedbackSubmit')}
            </Button>
          </ModalFooter>
        </form>
      </ModalContent>
    </Modal>
  )
}

/** The one feedback dialog of the window, shown while `openFeedbackDialog` asks for it. */
export function FeedbackDialogHost() {
  const { open } = useFeedbackDialog()
  return open ? <FeedbackDialog onClose={closeFeedbackDialog} /> : null
}
