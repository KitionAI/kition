import { useCallback, useEffect, useRef, useState } from 'react'
import { StarIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@/components/NoticeCard'
import { requestProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { useTranslation } from '@/i18n'
import { registerDesktopMenuHandler } from '@/services/desktopClient/runtime'
import { desktopStateSnapshot, firstSessionAfterUpdate, subscribeDesktopState } from '@/services/desktopState'
import { completeStarPrompt, HELP_MENU_STARRED_ACTION, putOffStarPrompt, starKitionOnGitHub } from './starPromptActions'
import { isValueMoment, starPromptClosedForGood, starPromptDue } from './starPromptRules'

const SURFACE_ID = 'star-prompt'

/**
 * How long after a value moment the card may still show: it asks right after a save or a clean
 * agent task, or waits for the next one, never minutes later out of context.
 */
export const VALUE_MOMENT_WINDOW_MS = 30_000

/**
 * The GitHub star prompt: after real use (`starPromptDue`), right after a value moment, at a quiet
 * moment through the proactive gate, and never in the first session after an update, a card in the
 * window's bottom-right corner asks for a star. Everything it decides on stays on this computer.
 * It also takes the Help menu's "Star Kition on GitHub" as an answer.
 */
export function StarPrompt({ appVersion }: { appVersion: string }) {
  const { t } = useTranslation('workspace')
  const [open, setOpen] = useState(false)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)

  const release = useCallback(() => {
    handle.current?.release()
    handle.current = null
    setOpen(false)
  }, [])

  useEffect(() => registerDesktopMenuHandler(({ action }) => {
    if (action === HELP_MENU_STARRED_ACTION) void completeStarPrompt()
  }), [])

  useEffect(() => {
    let live = true
    // Unknown until the stored version is read: no ask before that.
    let afterUpdate = true
    let withdraw: ReturnType<typeof setTimeout> | undefined
    void firstSessionAfterUpdate(appVersion).then((value) => {
      afterUpdate = value
    })

    const stop = subscribeDesktopState((state, cause) => {
      // Answered elsewhere (Settings › About, the Help menu, another window): the card goes.
      if (starPromptClosedForGood(state)) {
        if (handle.current) release()
        return
      }
      if (!isValueMoment(cause) || afterUpdate || handle.current || !starPromptDue(state, new Date())) return
      handle.current = requestProactiveSurface(SURFACE_ID, () => {
        const latest = desktopStateSnapshot()
        if (live && latest && starPromptDue(latest, new Date())) {
          setOpen(true)
          return
        }
        // The gate shows a surface as it is asked for: give the place up once the handle is kept.
        queueMicrotask(() => {
          if (live) release()
        })
      })
      clearTimeout(withdraw)
      withdraw = setTimeout(() => {
        if (live && handle.current && !handle.current.shown) release()
      }, VALUE_MOMENT_WINDOW_MS)
    })

    return () => {
      live = false
      stop()
      clearTimeout(withdraw)
      handle.current?.release()
      handle.current = null
    }
  }, [appVersion, release])

  if (!open) return null
  const star = () => {
    release()
    void starKitionOnGitHub()
  }
  const later = () => {
    release()
    void putOffStarPrompt()
  }
  return (
    <NoticeCard
      title={t('starPrompt.title')}
      primary={{ label: t('starPrompt.star'), icon: StarIcon, onClick: star }}
      secondary={{ label: t('starPrompt.later'), onClick: later }}
      onClose={later}
      className="star-prompt"
      testId="star-prompt"
    >
      {t('starPrompt.body')}
    </NoticeCard>
  )
}
