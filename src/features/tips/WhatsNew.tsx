import { useCallback, useEffect, useRef, useState } from 'react'
import { SparklesIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { isQuietMoment, requestReservedProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { releaseNotesURL } from '@/features/updates/public'
import { getCurrentLocale, useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'
import { appSession, claimDesktopState, confirmedUpdate, refreshDesktopState } from '@/services/desktopState'
import {
  createQuietMomentCounter,
  loadWhatsNew,
  WHATS_NEW_QUIET_MOMENT,
  whatsNewDue,
  whatsNewHighlights,
  whatsNewUnseen,
  withWhatsNewGivenBack,
  withWhatsNewSeen,
} from './whatsNewRules'

const SURFACE_ID = 'whats-new'

/** How often the card looks whether the moment turned quiet, while it waits for its quiet moment. */
export const QUIET_SAMPLE_MS = 500

/**
 * "What's new": in the first session after an update to a later version (one run of the app; never
 * the person's first session; only on positive evidence of the update, `confirmedUpdate`), at the
 * window's second quiet moment, through the proactive gate, a card in the window's bottom-right
 * corner shows the version's highlights (bundled, in the language shown when it renders) and "Read
 * the changelog". It shows once per version, and only for a version later than the one seen last:
 * the version is stored as seen, on the state read again, before the card shows, and the card
 * shows only if this window stored it, so another window or a reload of the run shows it no second
 * time. Right before it shows, the state is read again; a card stored as seen that never shows (the
 * window closed first, or the state moved on) is given back.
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
    /** The seen version this window stored over, while its card has not shown: given back if it never does. */
    let claimed: { previous: string | null } | null = null

    const giveBack = () => {
      const mine = claimed
      claimed = null
      if (!mine) return
      claimDesktopState((state) => withWhatsNewGivenBack(state, appVersion, mine.previous)).catch((error: unknown) => {
        console.warn('[whats-new] could not give back a card that never showed', error)
      })
    }

    // Read again; stored only if still unseen: the window (or reload) that stores it shows it.
    const reserve = async () => {
      await refreshDesktopState()
      let previous: string | null = null
      const stored = await claimDesktopState((state) => {
        if (!whatsNewUnseen(appVersion, state.whatsNewSeenVersion)) return null
        previous = state.whatsNewSeenVersion
        return withWhatsNewSeen(state, appVersion)
      })
      if (!stored) return false
      claimed = { previous }
      if (!live) giveBack()
      return live
    }

    // At a quiet moment after the reservation: read again, and show only if the version is still the one seen.
    const display = async (shown: unknown) => {
      const latest = await refreshDesktopState().catch((error: unknown) => {
        console.warn('[whats-new] could not read the usage state before showing', error)
        return null
      })
      if (!live) return
      if (latest?.whatsNewSeenVersion !== appVersion) {
        giveBack()
        release()
        return
      }
      claimed = null
      setFile(shown)
    }

    const ask = () => {
      if (!live || !bundled || handle.current) return
      const shown = bundled
      handle.current = requestReservedProactiveSurface(SURFACE_ID, {
        reserve,
        show: () => {
          void display(shown)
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
      const update = await confirmedUpdate(appVersion)
      const [state, session] = await Promise.all([refreshDesktopState(), appSession()])
      if (!live || !whatsNewDue(state, appVersion, update, session.startedAt)) {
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
      giveBack()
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
