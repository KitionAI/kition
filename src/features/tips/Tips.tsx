import { useEffect, useRef, useState } from 'react'
import { LightbulbIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { requestReservedProactiveSurface, subscribeProactiveMoments, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { useTranslation } from '@/i18n'
import { shortcutLabel } from '@/lib/shortcutLabel'
import { fixedAppShortcuts } from '@/services/appShortcuts'
import { refreshNotificationPolicy } from '@/services/desktopNotifications'
import { subscribeDesktopSettingsUpdated } from '@/services/desktopSettings'
import { appSession, claimDesktopState, refreshDesktopState, subscribeDesktopState, type AppSession } from '@/services/desktopState'
import { tipMomentOf } from './tipMoments'
import { tipDue, withTipGivenBack, withTipSeen, type Tip, type TipMoment } from './tipRules'

const SURFACE_ID = 'tip'

/** How long after its moment a tip may still show: never minutes later, out of context. */
export const TIP_MOMENT_WINDOW_MS = 30_000

/** A moment waiting to be checked, and until when it is in context (ms since the epoch). */
type Pending = { moment: TipMoment; until: number }

/** One tip asked for, from its check until it closes. */
type Request = {
  tip: Tip
  moment: TipMoment
  session: AppSession
  /** Its place in the proactive gate (absent only while the gate takes the request). */
  handle?: ProactiveSurfaceHandle
  /** Until when it may show (ms since the epoch): its moment's time in context, never restarted by the check. */
  until: number
  /** This window stored it as shown (`withTipSeen`) and it has not shown: given back if it never does. */
  claimed: boolean
  /** Whether the card showed. */
  shown: boolean
}

/** Gives back a tip stored as shown that never showed; it is tried once. */
function giveBack({ tip, session }: Request) {
  claimDesktopState((state) => withTipGivenBack(state, tip.id, session.id)).catch((error: unknown) => {
    console.warn('[tips] could not give back a tip that never showed', error)
  })
}

/**
 * Contextual tips: right after their moment (an editor opened, an agent turn whose changes Version
 * history keeps, an office file saved with a checkpoint), at a quiet moment through the proactive
 * gate, a card in the window's bottom-right corner shows one short tip, as `tipDue` allows. The
 * usage state and Settings › Notifications are read again before each decision. The tip is stored
 * as shown before it shows (`claimDesktopState`), and shows only if this window stored it, so
 * another window or a reload of this run shows no second one; right before it shows, Show tips and
 * the state are read again. A moment keeps its 30 s from when it came (a repeat restarts them);
 * one that comes while another is checked or asked for waits its turn while in context, one entry
 * a moment. A tip stored as shown that never shows is given back. Show tips turns them off, in any
 * window; a tip shown closes when the person uses the feature it is about.
 */
export function Tips() {
  const { t } = useTranslation('workspace')
  const [shown, setShown] = useState<string | null>(null)
  const close = useRef<() => void>(() => undefined)

  useEffect(() => {
    let live = true
    let showTips = false
    let checking = false
    let request: Request | null = null
    let queued: Pending[] = []
    let expire: ReturnType<typeof setTimeout> | undefined

    /** The request goes, its card with it; a tip stored for it and not shown is given back; the next moment is checked. */
    const withdraw = (mine: Request) => {
      if (request !== mine) return
      request = null
      clearTimeout(expire)
      mine.handle?.release()
      if (live) setShown(null)
      if (mine.claimed && !mine.shown) giveBack(mine)
      next()
    }
    close.current = () => {
      if (request) withdraw(request)
    }

    /** Withdraws `mine` when its time in context ends before it shows. */
    const keepUntilDeadline = (mine: Request) => {
      clearTimeout(expire)
      expire = setTimeout(() => {
        if (!mine.shown) withdraw(mine)
      }, Math.max(0, mine.until - Date.now()))
    }
    const current = (mine: Request) => live && request === mine && Date.now() <= mine.until

    const turnedOff = (policy: { showTips: boolean }) => {
      showTips = policy.showTips
      if (!showTips && request) withdraw(request)
    }
    void refreshNotificationPolicy().then(turnedOff, () => undefined)
    const stopSettings = subscribeDesktopSettingsUpdated((settings) => turnedOff(settings.notifications))

    // Another window may have turned tips off: read the settings again when this one comes back.
    const recheckSettings = () => {
      if (request) void refreshNotificationPolicy().then(turnedOff, () => undefined)
    }
    window.addEventListener('focus', recheckSettings)

    const stopState = subscribeDesktopState((state, cause) => {
      const mine = request
      if (!mine) return
      // The feature a tip is about used: the tip has done its work, or is no longer due.
      if (state.tips.featuresUsed?.includes(mine.tip.feature)) {
        withdraw(mine)
        return
      }
      if (cause !== 'refresh') return
      // Another window's change: a tip not stored yet that is no longer due goes.
      if (!mine.claimed && tipDue(mine.moment, state, { showTips, session: mine.session })?.id !== mine.tip.id) {
        withdraw(mine)
        return
      }
      recheckSettings()
    })

    // Settings and state read again; stored only if still due and in time: the window that stores it shows it.
    const reserve = async (mine: Request) => {
      showTips = (await refreshNotificationPolicy()).showTips
      if (!current(mine)) return false
      const stored = await claimDesktopState((latest) => (tipDue(mine.moment, latest, { showTips, session: mine.session })?.id === mine.tip.id ? withTipSeen(latest, mine.tip.id, mine.session.id) : null))
      if (!stored) return false
      mine.claimed = true
      if (!current(mine)) {
        withdraw(mine)
        return false
      }
      return true
    }

    // At a quiet moment after the reservation: Show tips and the state read again, shown only if still wanted and in time.
    const display = async (mine: Request) => {
      let latest
      try {
        const [policy, state] = await Promise.all([refreshNotificationPolicy(), refreshDesktopState()])
        showTips = policy.showTips
        latest = state
      } catch (error) {
        console.warn('[tips] could not read the settings or the usage state before showing', error)
        withdraw(mine)
        return
      }
      if (request !== mine) return
      if (!current(mine) || !showTips || latest.tips.featuresUsed?.includes(mine.tip.feature)) {
        withdraw(mine)
        return
      }
      mine.shown = true
      clearTimeout(expire)
      setShown(mine.tip.id)
    }

    const ask = async ({ moment, until }: Pending) => {
      const [state, policy, session] = await Promise.all([refreshDesktopState(), refreshNotificationPolicy(), appSession()])
      showTips = policy.showTips
      const tip = tipDue(moment, state, { showTips, session })
      if (!live || !tip || request || Date.now() > until) return
      const mine: Request = { tip, moment, session, until, claimed: false, shown: false }
      request = mine
      keepUntilDeadline(mine)
      mine.handle = requestReservedProactiveSurface(`${SURFACE_ID}:${tip.id}`, {
        reserve: () => reserve(mine),
        show: () => {
          void display(mine)
        },
        decline: () => withdraw(mine),
      })
    }

    /** Checks the next moment in context, one at a time, while no tip is asked for or shown. */
    function next() {
      if (!live || checking || request) return
      const now = Date.now()
      queued = queued.filter((entry) => entry.until >= now)
      const entry = queued.shift()
      if (!entry) return
      checking = true
      void ask(entry).catch((error: unknown) => console.warn('[tips] could not read the usage state', error)).finally(() => {
        checking = false
        next()
      })
    }

    const stopMoments = subscribeProactiveMoments((happened) => {
      const moment = tipMomentOf(happened)
      if (!moment) return
      const until = Date.now() + TIP_MOMENT_WINDOW_MS
      // The same moment again (another save of an office file) keeps a waiting tip in context.
      if (request && !request.shown && request.moment === moment) {
        request.until = until
        keepUntilDeadline(request)
        return
      }
      queued = [...queued.filter((entry) => entry.moment !== moment), { moment, until }]
      next()
    })

    return () => {
      live = false
      stopSettings()
      stopState()
      stopMoments()
      window.removeEventListener('focus', recheckSettings)
      clearTimeout(expire)
      const mine = request
      request = null
      queued = []
      close.current = () => undefined
      mine?.handle?.release()
      if (mine?.claimed && !mine.shown) giveBack(mine)
    }
  }, [])

  if (!shown) return null
  return (
    <NoticeCard
      title={t(`tips.${shown}.title`)}
      icon={LightbulbIcon}
      primary={{ label: t('tips.gotIt'), onClick: () => close.current() }}
      onClose={() => close.current()}
      testId="tip-card"
    >
      {t(`tips.${shown}.body`, { shortcut: shortcutLabel(fixedAppShortcuts.editorCommandPalette) })}
    </NoticeCard>
  )
}
