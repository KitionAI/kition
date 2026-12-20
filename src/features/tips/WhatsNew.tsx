import { useCallback, useEffect, useRef, useState } from 'react'
import { SparklesIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@/components/NoticeCard'
import { isQuietMoment, requestProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { releaseNotesURL } from '@/features/updates/public'
import { getCurrentLocale, useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'
import { desktopStateSnapshot, firstSessionAfterUpdate, loadDesktopState, updateDesktopState } from '@/services/desktopState'
import { createQuietMomentCounter, loadWhatsNew, WHATS_NEW_QUIET_MOMENT, whatsNewDue, withWhatsNewSeen } from './whatsNewRules'

const SURFACE_ID = 'whats-new'

/** How often the card looks whether the moment turned quiet, while it waits for its quiet moment. */
export const QUIET_SAMPLE_MS = 500

/**
 * "What's new": in the first session after an update (never the person's first session), at the
 * session's second quiet moment, through the proactive gate, a card in the window's bottom-right
 * corner shows the version's highlights (bundled, in the person's language) and "Read the
 * changelog". It shows once per version.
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
      handle.current = requestProactiveSurface(SURFACE_ID, () => {
        const latest = desktopStateSnapshot()
        if (live && latest && latest.whatsNewSeenVersion !== appVersion) {
          setHighlights(shown)
          void updateDesktopState((state) => withWhatsNewSeen(state, appVersion)).catch((error: unknown) => console.warn('[whats-new] could not store the version as seen', error))
          return
        }
        // The gate shows a surface as it is asked for: give the place up once the handle is kept.
        queueMicrotask(() => {
          if (live) release()
        })
      })
    }

    // Counted from the session's start, while the due check reads the state and the file.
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
      const state = await loadDesktopState()
      if (!live || !whatsNewDue(state, appVersion, afterUpdate)) {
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
