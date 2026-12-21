import { useCallback, useEffect, useRef, useState } from 'react'
import { StarIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { requestReservedProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { useTranslation } from '@/i18n'
import { registerDesktopMenuHandler } from '@/services/desktopClient/runtime'
import { claimDesktopState, firstSessionAfterUpdate, refreshDesktopState, subscribeDesktopState } from '@/services/desktopState'
import { completeStarPrompt, HELP_MENU_STARRED_ACTION, starKitionOnGitHub } from './starPromptActions'
import { isValueMoment, starPromptDue, withStarPromptAsked } from './starPromptRules'

const SURFACE_ID = 'star-prompt'

/**
 * How long after a value moment the card may still show: it asks right after a save or a clean
 * agent task, or waits for the next one, never minutes later out of context. Each value moment
 * while it waits starts the time again.
 */
export const VALUE_MOMENT_WINDOW_MS = 30_000

/**
 * The GitHub star prompt: after real use (`starPromptDue`), right after a value moment, at a quiet
 * moment through the proactive gate, and never in the first session after an update, a card in the
 * window's bottom-right corner asks for a star. Before the card shows, the ask is stored on the
 * state read again (`claimDesktopState`), and the card shows only if this window stored it: of two
 * windows, one asks. Later, × and Escape only close it. When another window's change is read
 * (`refresh`), a card asked for here goes if the prompt was answered, and a request still waiting
 * goes if the prompt is no longer due. Everything it decides on stays on this computer. It also
 * takes the Help menu's "Star Kition on GitHub" as an answer.
 */
export function StarPrompt({ appVersion }: { appVersion: string }) {
  const { t } = useTranslation('workspace')
  const [open, setOpen] = useState(false)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)

  const close = useCallback(() => {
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

    // A request not shown within the window of its value moment is withdrawn.
    const keepInContext = () => {
      clearTimeout(withdraw)
      withdraw = setTimeout(() => {
        if (live && handle.current && !handle.current.shown) close()
      }, VALUE_MOMENT_WINDOW_MS)
    }

    // Read again, then stored only if it is still due: the window that stores the ask shows the card.
    const reserve = async () => {
      await refreshDesktopState()
      const now = new Date()
      return claimDesktopState((latest) => (starPromptDue(latest, now) ? withStarPromptAsked(latest, now) : null))
    }

    const stop = subscribeDesktopState((state, cause) => {
      // Answered here or elsewhere (Settings › About, the Help menu, another window): the card goes.
      if (state.starPrompt.completed) {
        if (handle.current) close()
        return
      }
      const waiting = handle.current !== null && !handle.current.shown
      // Another window asked meanwhile: this one's request goes.
      if (waiting && !starPromptDue(state, new Date())) {
        close()
        return
      }
      if (!isValueMoment(cause) || afterUpdate) return
      if (waiting) {
        keepInContext()
        return
      }
      if (handle.current || !starPromptDue(state, new Date())) return
      handle.current = requestReservedProactiveSurface(SURFACE_ID, {
        reserve,
        show: () => {
          if (live) setOpen(true)
        },
        decline: () => {
          if (live) close()
        },
      })
      keepInContext()
    })

    return () => {
      live = false
      stop()
      clearTimeout(withdraw)
      handle.current?.release()
      handle.current = null
    }
  }, [appVersion, close])

  if (!open) return null
  const star = () => {
    close()
    void starKitionOnGitHub()
  }
  return (
    <NoticeCard
      title={t('starPrompt.title')}
      primary={{ label: t('starPrompt.star'), icon: StarIcon, onClick: star }}
      secondary={{ label: t('starPrompt.later'), onClick: close }}
      onClose={close}
      className="star-prompt"
      testId="star-prompt"
    >
      {t('starPrompt.body')}
    </NoticeCard>
  )
}
