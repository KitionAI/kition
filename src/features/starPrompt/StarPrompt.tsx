import { useCallback, useEffect, useRef, useState } from 'react'
import { StarIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { requestProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { useTranslation } from '@/i18n'
import { registerDesktopMenuHandler } from '@/services/desktopClient/runtime'
import { desktopStateSnapshot, firstSessionAfterUpdate, subscribeDesktopState, type DesktopUsageState } from '@/services/desktopState'
import { completeStarPrompt, HELP_MENU_STARRED_ACTION, recordStarPromptAsked, starKitionOnGitHub } from './starPromptActions'
import { DAY_MS, isValueMoment, STAR_PROMPT_RULES, starPromptDue } from './starPromptRules'

const SURFACE_ID = 'star-prompt'

/**
 * How long after a value moment the card may still show: it asks right after a save or a clean
 * agent task, or waits for the next one, never minutes later out of context.
 */
export const VALUE_MOMENT_WINDOW_MS = 30_000

/**
 * The GitHub star prompt: after real use (`starPromptDue`), right after a value moment, at a quiet
 * moment through the proactive gate, and never in the first session after an update, a card in the
 * window's bottom-right corner asks for a star. The ask counts as the card shows; Later, × and
 * Escape only close it. Everything it decides on stays on this computer. It also takes the Help
 * menu's "Star Kition on GitHub" as an answer.
 */
export function StarPrompt({ appVersion }: { appVersion: string }) {
  const { t } = useTranslation('workspace')
  const [open, setOpen] = useState(false)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)
  // The end of the cooldown of this window's last ask, known at once: the stored ask is still
  // being written, and a value moment already on its way must not ask a second time.
  const askedUntil = useRef(0)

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

    const due = (state: DesktopUsageState, now: Date) => now.getTime() >= askedUntil.current && starPromptDue(state, now)

    const stop = subscribeDesktopState((state, cause) => {
      // Answered elsewhere (Settings › About, the Help menu, another window): the card goes.
      if (state.starPrompt.completed) {
        if (handle.current) close()
        return
      }
      if (!isValueMoment(cause) || afterUpdate || handle.current || !due(state, new Date())) return
      handle.current = requestProactiveSurface(SURFACE_ID, () => {
        const latest = desktopStateSnapshot()
        const now = new Date()
        if (live && latest && due(latest, now)) {
          askedUntil.current = now.getTime() + STAR_PROMPT_RULES.cooldownDays * DAY_MS
          setOpen(true)
          void recordStarPromptAsked(now)
          return
        }
        // The gate shows a surface as it is asked for: give the place up once the handle is kept.
        queueMicrotask(() => {
          if (live) close()
        })
      })
      clearTimeout(withdraw)
      withdraw = setTimeout(() => {
        if (live && handle.current && !handle.current.shown) close()
      }, VALUE_MOMENT_WINDOW_MS)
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
