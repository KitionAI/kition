import { useEffect, useRef, useState, type ClipboardEvent, type DragEvent, type FormEvent } from 'react'
import { ImageIcon, LoaderCircleIcon as LoaderCircle, XIcon as X } from '@kition/tessera/icons/react'
import { Button, Modal, ModalContent, ModalDescription, ModalFooter, ModalHeader, ModalTitle, TextInput, Textarea } from '@kition/tessera/ui'

import { useKitionAccount } from '@/features/account/public'
import { useTranslation } from '@/i18n'
import { notify } from '@/lib/notify'
import { useDelayedFlag } from '@/lib/useDelayedFlag'
import { submitFeedbackReport } from '@/services/desktop'
import { closeFeedbackDialog, useFeedbackDialogOpen } from '../feedbackDialog'
import { clearFeedbackDraft, readFeedbackDraft, writeFeedbackDraft, type FeedbackDraft, type FeedbackScreenshot } from '../lib/feedbackDraft'
import { feedbackOutcomeToast } from '../lib/feedbackOutcome'
import {
  MAX_SCREENSHOT_BYTES,
  MAX_SCREENSHOTS,
  readScreenshot,
  sortScreenshots,
  transferredFiles,
  type RefusedScreenshot,
} from '../lib/feedbackScreenshots'

const MIN_FEEDBACK_LENGTH = 10
const MAX_FEEDBACK_LENGTH = 500
/** A send is a network call that may pass 1 s: its spinner shows once it has run 200 ms. */
const SPINNER_DELAY_MS = 200

/**
 * The feedback dialog: a message, an optional email and screenshots pasted or dropped into it. The
 * draft stays on this computer until it is sent (`feedbackDraft.ts`); a failed send keeps the
 * dialog and says why; a sent one closes it, and a toast says what went (the feedback service takes
 * text only, so it names each screenshot that did not).
 */
function FeedbackDialog({ onClose }: { onClose: () => void }) {
  const { t, i18n } = useTranslation('settings')
  const account = useKitionAccount()
  const session = account.state.session
  const [draft, setDraft] = useState<FeedbackDraft>(() => {
    const kept = readFeedbackDraft()
    return { ...kept, email: kept.email || session?.user_email || '' }
  })
  const [refused, setRefused] = useState<RefusedScreenshot[]>([])
  const [dragging, setDragging] = useState(false)
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState('')
  const showSpinner = useDelayedFlag(submitting, SPINNER_DELAY_MS)
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  const messageLength = Array.from(draft.message.trim()).length
  const canSubmit = messageLength >= MIN_FEEDBACK_LENGTH && messageLength <= MAX_FEEDBACK_LENGTH
  const sizeLimit = new Intl.NumberFormat(i18n.language, { style: 'unit', unit: 'megabyte', unitDisplay: 'short' })
    .format(MAX_SCREENSHOT_BYTES / (1024 * 1024))

  function update(next: Partial<FeedbackDraft>) {
    setDraft((current) => {
      const merged = { ...current, ...next }
      writeFeedbackDraft(merged)
      return merged
    })
    setError('')
  }

  async function addFiles(files: File[]) {
    if (!files.length) return
    const { accepted, refused: notAdded } = sortScreenshots(files, draft.screenshots.length)
    setRefused(notAdded)
    const read = await Promise.all(accepted.map((file) => readScreenshot(file).catch(() => null)))
    const added = read.filter((shot): shot is FeedbackScreenshot => shot !== null)
    if (added.length && mounted.current) {
      setDraft((current) => {
        const merged = { ...current, screenshots: [...current.screenshots, ...added].slice(0, MAX_SCREENSHOTS) }
        writeFeedbackDraft(merged)
        return merged
      })
    }
  }

  function onPaste(event: ClipboardEvent<HTMLElement>) {
    const files = transferredFiles(event.clipboardData)
    if (!files.length) return
    event.preventDefault()
    void addFiles(files)
  }

  function onDragOver(event: DragEvent<HTMLElement>) {
    if (!Array.from(event.dataTransfer.types).includes('Files')) return
    event.preventDefault()
    setDragging(true)
  }

  function onDrop(event: DragEvent<HTMLElement>) {
    setDragging(false)
    const files = transferredFiles(event.dataTransfer)
    if (!files.length) return
    event.preventDefault()
    void addFiles(files)
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!canSubmit || submitting) return
    setSubmitting(true)
    setError('')
    const screenshots = draft.screenshots.length
    try {
      // The feedback service takes the text and the email only: no screenshot goes with it.
      const result = await submitFeedbackReport({
        description: draft.message.trim(),
        contact_email: draft.email.trim(),
        access_token: session?.access_token,
      })
      clearFeedbackDraft()
      const toast = feedbackOutcomeToast(t, { ticketId: result.ticket_id, screenshots, attached: 0 })
      notify.success(toast.title, { description: toast.description })
      onClose()
    } catch {
      // Closed while it was sending: the dialog cannot say it, so the toast does.
      if (mounted.current) setError(t('about.feedbackSubmitFailed'))
      else notify.error(t('about.feedbackSubmitFailed'))
    } finally {
      if (mounted.current) setSubmitting(false)
    }
  }

  return (
    <Modal open onOpenChange={(open) => (open ? undefined : onClose())}>
      <ModalContent size="md" className="gap-0 p-0" data-testid="feedback-dialog">
        <form data-testid="feedback-form" onSubmit={(event) => void submit(event)}>
          <ModalHeader className="space-y-2 border-b px-5 py-4">
            <ModalTitle>{t('about.feedbackFormTitle')}</ModalTitle>
            <ModalDescription>{t('about.feedbackFormDescription')}</ModalDescription>
          </ModalHeader>
          <div
            className="space-y-4 px-5 py-4"
            onPaste={onPaste}
            onDragOver={onDragOver}
            onDragLeave={() => setDragging(false)}
            onDrop={onDrop}
          >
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

            <div className="space-y-2" data-testid="feedback-screenshots">
              <span className="block text-sm font-medium text-foreground">{t('about.feedbackScreenshotsLabel')}</span>
              <div className="feedback-dialog__drop" data-dragging={dragging || undefined}>
                <ImageIcon className="size-4 shrink-0" aria-hidden="true" />
                <span>{t('about.feedbackScreenshotsHint', { max: MAX_SCREENSHOTS, size: sizeLimit })}</span>
              </div>
              {draft.screenshots.length ? (
                <ul className="flex flex-wrap gap-2">
                  {draft.screenshots.map((shot) => (
                    <li key={shot.id} className="feedback-dialog__shot" data-testid="feedback-screenshot">
                      <img src={shot.url} alt={shot.name} />
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        iconOnly
                        aria-label={t('about.feedbackScreenshotRemove', { name: shot.name })}
                        disabled={submitting}
                        onClick={() => update({ screenshots: draft.screenshots.filter((each) => each.id !== shot.id) })}
                      >
                        <X className="size-3.5" />
                      </Button>
                    </li>
                  ))}
                </ul>
              ) : null}
              {draft.screenshots.length ? (
                <p className="text-xs text-muted-foreground" data-testid="feedback-screenshots-text-only">{t('about.feedbackScreenshotsTextOnly')}</p>
              ) : null}
              {refused.length ? (
                <ul className="space-y-1 text-xs text-muted-foreground" role="status" data-testid="feedback-screenshots-refused">
                  {refused.map((each) => (
                    <li key={`${each.reason}-${each.name}`}>
                      {each.reason === 'tooLarge'
                        ? t('about.feedbackScreenshotTooLarge', { name: each.name, size: sizeLimit })
                        : each.reason === 'tooMany'
                          ? t('about.feedbackScreenshotTooMany', { name: each.name, max: MAX_SCREENSHOTS })
                          : t('about.feedbackScreenshotNotImage', { name: each.name })}
                    </li>
                  ))}
                </ul>
              ) : null}
            </div>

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

            {error ? <div className="settings-feedback" role="alert">{error}</div> : null}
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
  const open = useFeedbackDialogOpen()
  return open ? <FeedbackDialog onClose={closeFeedbackDialog} /> : null
}
