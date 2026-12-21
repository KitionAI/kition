import { useCallback, useEffect, useRef, useState } from 'react'
import { SparklesIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { isQuietMoment, requestReservedProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { releaseNotesURL } from '@/features/updates/public'
import { getCurrentLocale, useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'
import { appSession, claimDesktopState, firstSessionAfterUpdate, refreshDesktopState } from '@/services/desktopState'
import {
  createQuietMomentCounter,
  loadWhatsNew,
  WHATS_NEW_QUIET_MOMENT,
  whatsNewDue,
  whatsNewHighlights,
  whatsNewUnseen,
  withWhatsNewSeen,
} from './whatsNewRules'

const SURFACE_ID = 'whats-new'

/** How often the card looks whether the moment turned quiet, while it waits for its quiet moment. */
export const QUIET_SAMPLE_MS = 500

/**
 * "What's new": in the first session after an update (one run of the app; never the person's first
 * session), at the window's second quiet moment, through the proactive gate, a card in the
 * window's bottom-right corner shows the version's highlights (bundled, in the language shown when
 * it renders) and "Read the changelog". It shows once per version, and only for a version later
 * than the one seen last: the version is stored as seen, on the state read again, before the card
 * shows, and the card shows only if this window stored it, so another window or a reload of the
 * run shows it no second time.
 */
export function WhatsNew({ appVersion }: { appVersion: string }) {
  const { t } = useTranslation('workspace')
  const [file, setFile] = useState<unknown>(null)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)

  const release = useCallback(() => {
    handle.current?.release()
    handle.current = null
    setFile(null)
  }, [])

  useEffect(() => {
    let live = true
    let sampler: ReturnType<typeof setTimeout> | undefined
    const quietMoments = createQuietMomentCounter()
    let bundled: unknown = null
    let reached = false

    const ask = () => {
      if (!live || !bundled || handle.current) return
      const shown = bundled
      handle.current = requestReservedProactiveSurface(SURFACE_ID, {
        // Read again; stored only if still unseen: the window (or reload) that stores it shows it.
        reserve: async () => {
          await refreshDesktopState()
          return claimDesktopState((state) => (whatsNewUnseen(appVersion, state.whatsNewSeenVersion) ? withWhatsNewSeen(state, appVersion) : null))
        },
        show: () => {
          if (live) setFile(shown)
        },
        decline: () => {
          if (live) release()
        },
      })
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
      const [state, session] = await Promise.all([refreshDesktopState(), appSession()])
      if (!live || !whatsNewDue(state, appVersion, afterUpdate, session.startedAt)) {
        clearTimeout(sampler)
        return
      }
      bundled = await loadWhatsNew(appVersion, getCurrentLocale())
      if (!bundled) clearTimeout(sampler)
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

  // The lines of the language shown now: a change of language while the card shows changes them.
  const highlights = file ? whatsNewHighlights(file, appVersion, getCurrentLocale()) : null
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
