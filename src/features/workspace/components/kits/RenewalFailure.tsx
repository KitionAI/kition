import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'
import { FileNotice } from '@/components/states'
import { openUntitledDocument } from '@/features/kits/public'
import { notify } from '@/lib/notify'
import { readRenewedDocument } from '@/services/desktop'
import { copyName } from './useRenewedFile'

/** What the desktop says of a design larger than Mockup opens (`earlier_design.rs`): no copy helps then. */
const TOO_LARGE = /too large to copy/

/**
 * Shown in place of the editor when the copy of an earlier design could not be made, or Kition could not tell whose
 * the file is: the file is unchanged, why, and what to do. The copy opens unsaved, so that the person chooses where
 * it goes when the design's own folder takes no file.
 */
export function RenewalFailure({ path, error, isEarlier, retry }: { path: string; error: string; isEarlier: boolean; retry: () => void }) {
  const { t } = useTranslation('workspace')
  const [opening, setOpening] = useState(false)
  const name = path.split('/').pop() ?? path
  const tooLarge = TOO_LARGE.test(error)
  const openCopy = async () => {
    setOpening(true)
    try {
      // Its first save goes to a place nobody knows yet: the person hears then that the versions stayed here.
      const opened = openUntitledDocument({ bytes: await readRenewedDocument(path), name: copyName(path), whenSaved: t('kitEditor.earlierVersionsStay', { name }) })
      if (!opened) throw new Error(t('kitEditor.earlierCopyNoEditor', { name: copyName(path) }))
    } catch (reason) {
      notify.error(t('kitEditor.openFailedTitle', { name: copyName(path) }), { description: reason instanceof Error ? reason.message : String(reason) })
    } finally {
      setOpening(false)
    }
  }
  const message = tooLarge ? 'kitEditor.earlierDesignTooLarge' : isEarlier ? 'kitEditor.earlierDesignFailed' : 'kitEditor.earlierDesignUnread'
  return (
    <div className="flex h-full items-center justify-center bg-background p-8">
      <FileNotice title={t('kitEditor.openFailedTitle', { name })} message={t(message)} detail={error} data-testid="renewal-failed">
        <div className="flex flex-wrap gap-2">
          <Button size="md" variant="secondary" onClick={retry} data-testid="renewal-retry">
            {t('kitEditor.tryAgain')}
          </Button>
          {isEarlier && !tooLarge ? (
            <Button size="md" variant="secondary" disabled={opening} onClick={() => void openCopy()} data-testid="renewal-open-copy">
              {t('kitEditor.openEarlierCopy')}
            </Button>
          ) : null}
        </div>
      </FileNotice>
    </div>
  )
}
