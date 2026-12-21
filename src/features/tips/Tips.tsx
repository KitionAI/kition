import { useCallback, useEffect, useRef, useState } from 'react'
import { LightbulbIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { requestProactiveSurface, subscribeProactiveMoments, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { useTranslation } from '@/i18n'
import { shortcutLabel } from '@/lib/shortcutLabel'
import { fixedAppShortcuts } from '@/services/appShortcuts'
import { ensureNotificationPolicyLoaded } from '@/services/desktopNotifications'
import { subscribeDesktopSettingsUpdated } from '@/services/desktopSettings'
import { appSession, claimDesktopState, loadDesktopState, subscribeDesktopState } from '@/services/desktopState'
import { createTipMomentTracker } from './tipMoments'
import { tipDue, withTipSeen, type Tip, type TipMoment } from './tipRules'

const SURFACE_ID = 'tip'

/** How long after its moment a tip may still show: never minutes later, out of context. */
export const TIP_MOMENT_WINDOW_MS = 30_000

/**
 * Contextual tips: right after their moment (an editor opened, an AI edit, an office file saved),
 * at a quiet moment through the proactive gate, a card in the window's bottom-right corner shows
 * one short tip, as `tipDue` allows. The tip is stored as shown before it shows, so another window
 * or a reload of this run shows no second one. Settings › Notifications › Show tips turns them
 * off, and a tip shown closes when the person uses the feature it is about.
 */
export function Tips() {
  const { t } = useTranslation('workspace')
  const [shown, setShown] = useState<string | null>(null)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)
  /** The tip asked for or shown, while `handle` holds its place. */
  const asked = useRef<Tip | null>(null)

  const release = useCallback(() => {
    handle.current?.release()
    handle.current = null
    asked.current = null
    setShown(null)
  }, [])

  useEffect(() => {
    let live = true
    let showTips = false
    let asking = false
    let withdraw: ReturnType<typeof setTimeout> | undefined
    void ensureNotificationPolicyLoaded().then((policy) => {
      showTips = policy.showTips
    }, () => undefined)

    const stopSettings = subscribeDesktopSettingsUpdated((settings) => {
      showTips = settings.notifications.showTips
      if (!showTips && handle.current) release()
    })

    // The feature a tip is about used while it shows: the tip has done its work.
    const stopState = subscribeDesktopState((state) => {
      if (asked.current && state.tips.featuresUsed?.includes(asked.current.feature)) release()
    })

    // A tip not shown within the window of its moment is withdrawn.
    const waitForQuiet = () => {
      clearTimeout(withdraw)
      withdraw = setTimeout(() => {
        if (live && handle.current && !handle.current.shown) release()
      }, TIP_MOMENT_WINDOW_MS)
    }

    const ask = async (moment: TipMoment) => {
      const [state, policy, session] = await Promise.all([loadDesktopState(), ensureNotificationPolicyLoaded(), appSession()])
      showTips = policy.showTips
      const tip = tipDue(moment, state, { showTips, session })
      if (!live || !tip || handle.current) return
      asked.current = tip
      const mine = requestProactiveSurface(`${SURFACE_ID}:${tip.id}`, () => {
        // Stored first, on the state read again: the window (or reload) that stores it shows it.
        claimDesktopState((latest) => (tipDue(moment, latest, { showTips, session })?.id === tip.id ? withTipSeen(latest, tip.id, session.id) : null)).then(
          (claimed) => {
            if (!live || handle.current !== mine) return
            if (claimed) setShown(tip.id)
            else release()
          },
          (error: unknown) => {
            console.warn('[tips] could not store the tip as shown', error)
            if (live && handle.current === mine) release()
          },
        )
      })
      handle.current = mine
      waitForQuiet()
    }

    const tipMoment = createTipMomentTracker()
    const stopMoments = subscribeProactiveMoments((happened) => {
      const moment = tipMoment(happened)
      if (!moment) return
      // The same moment again (another save of an office file) keeps a waiting tip in context.
      if (handle.current && !handle.current.shown && asked.current?.moment === moment) waitForQuiet()
      if (asking || handle.current) return
      asking = true
      void ask(moment).catch((error: unknown) => console.warn('[tips] could not read the usage state', error)).finally(() => {
        asking = false
      })
    })

    return () => {
      live = false
      stopSettings()
      stopState()
      stopMoments()
      clearTimeout(withdraw)
      handle.current?.release()
      handle.current = null
    }
  }, [release])

  if (!shown) return null
  return (
    <NoticeCard
      title={t(`tips.${shown}.title`)}
      icon={LightbulbIcon}
      primary={{ label: t('tips.gotIt'), onClick: release }}
      onClose={release}
      testId="tip-card"
    >
      {t(`tips.${shown}.body`, { shortcut: shortcutLabel(fixedAppShortcuts.editorCommandPalette) })}
    </NoticeCard>
  )
}
