import { useCallback, useEffect, useRef, useState } from 'react'
import { SparklesIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { isQuietMoment, requestProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { releaseNotesURL } from '@/features/updates/public'
import { getCurrentLocale, useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'
import { appSession, claimDesktopState, firstSessionAfterUpdate, loadDesktopState } from '@/services/desktopState'
import { createQuietMomentCounter, loadWhatsNew, WHATS_NEW_QUIET_MOMENT, whatsNewDue, withWhatsNewSeen } from './whatsNewRules'

const SURFACE_ID = 'whats-new'

/** How often the card looks whether the moment turned quiet, while it waits for its quiet moment. */
export const QUIET_SAMPLE_MS = 500

/**
 * "What's new": in the first session after an update (one run of the app; never the person's first
 * session), at the window's second quiet moment, through the proactive gate, a card in the
 * window's bottom-right corner shows the version's highlights (bundled, in the person's language)
 * and "Read the changelog". It shows once per version: the version is stored as seen before the
 * card shows, so another window, or a reload, of the run shows it no second time.
 */
export function WhatsNew({ appVersion }: { appVersion: string }) {
  const { t } = useTranslation('workspace')
  const [highlights, setHighlights] = useState<string[] | null>(null)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)

  const release = useCallback(() => {
    handle.current?.release()
    handle.current = null
    setHighlights(null)
  }, [])

  useEffect(() => {
    let live = true
    let sampler: ReturnType<typeof setTimeout> | undefined
    const quietMoments = createQuietMomentCounter()
    let lines: string[] | null = null
    let reached = false

    const ask = () => {
      if (!live || !lines || handle.current) return
      const shown = lines
      const mine = requestProactiveSurface(SURFACE_ID, () => {
        // Stored first, on the state read again: the window (or reload) that stores it shows it.
        claimDesktopState((state) => (state.whatsNewSeenVersion !== appVersion ? withWhatsNewSeen(state, appVersion) : null)).then(
          (claimed) => {
            if (!live || handle.current !== mine) return
            if (claimed) setHighlights(shown)
            else release()
          },
          (error: unknown) => {
            console.warn('[whats-new] could not store the version as seen', error)
            if (live && handle.current === mine) release()
          },
        )
      })
      handle.current = mine
    }

    // Counted from the window's start, while the due check reads the state and the file.
    const sample = () => {
      if (!live) return
      if (quietMoments(isQuietMoment()) >= WHATS_NEW_QUIET_MOMENT) {
        reached = true
        ask()
        return
      }
      sampler = setTimeout(sample, QUIET_SAMPLE_MS)
    }
    sample()

    void (async () => {
      const afterUpdate = await firstSessionAfterUpdate(appVersion)
      const [state, session] = await Promise.all([loadDesktopState(), appSession()])
      if (!live || !whatsNewDue(state, appVersion, afterUpdate, session.startedAt)) {
        clearTimeout(sampler)
        return
      }
      lines = await loadWhatsNew(appVersion, getCurrentLocale())
      if (!lines) clearTimeout(sampler)
      else if (reached) ask()
    })().catch((error: unknown) => {
      clearTimeout(sampler)
      console.warn('[whats-new] could not read the usage state', error)
    })

    return () => {
      live = false
      clearTimeout(sampler)
      handle.current?.release()
      handle.current = null
    }
  }, [appVersion, release])

  if (!highlights) return null
  const readChangelog = () => {
    release()
    void openExternalURL(releaseNotesURL(appVersion)).catch((error: unknown) => console.warn('[whats-new] could not open the changelog', error))
  }
  return (
    <NoticeCard
      title={t('whatsNew.title', { version: appVersion })}
      icon={SparklesIcon}
      primary={{ label: t('whatsNew.readChangelog'), onClick: readChangelog }}
      onClose={release}
      testId="whats-new"
    >
      <ul className="m-0 flex list-disc flex-col gap-1 pl-4">
        {highlights.map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
    </NoticeCard>
  )
}
