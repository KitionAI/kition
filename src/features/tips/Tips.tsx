import { useCallback, useEffect, useRef, useState } from 'react'
import { LightbulbIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { canShowDocumentHistory } from '@/features/history/public'
import { requestReservedProactiveSurface, subscribeProactiveMoments, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { useTranslation } from '@/i18n'
import { shortcutLabel } from '@/lib/shortcutLabel'
import { fixedAppShortcuts } from '@/services/appShortcuts'
import { documentStoreStatus } from '@/services/desktop'
import { refreshNotificationPolicy } from '@/services/desktopNotifications'
import { subscribeDesktopSettingsUpdated } from '@/services/desktopSettings'
import { appSession, claimDesktopState, refreshDesktopState, subscribeDesktopState, type AppSession } from '@/services/desktopState'
import { tipMomentOf, type NotedTipMoment } from './tipMoments'
import { tipDue, withTipSeen, type Tip, type TipMoment } from './tipRules'

const SURFACE_ID = 'tip'

/** How long after its moment a tip may still show: never minutes later, out of context. */
export const TIP_MOMENT_WINDOW_MS = 30_000

/**
 * Whether the saved document at `path` keeps versions: it is open in an editor whose version
 * history shows (`kdm-state`), and this window writes the workspace's document store. A new
 * document or a file from outside the workspace has none.
 */
async function keepsVersions(path: string | undefined): Promise<boolean> {
  if (!path || !canShowDocumentHistory(path)) return false
  return (await documentStoreStatus().catch(() => ({ writable: false }))).writable
}

/**
 * Contextual tips: right after their moment (an editor opened, an agent turn whose changes Version
 * history keeps, an office file with versions saved), at a quiet moment through the proactive
 * gate, a card in the window's bottom-right corner shows one short tip, as `tipDue` allows. The
 * usage state and Settings › Notifications are read again before each decision. The tip is stored
 * as shown before it shows (`claimDesktopState`), and shows only if this window stored it, so
 * another window or a reload of this run shows no second one. A moment that comes while another is
 * being checked waits its turn while it is in context. Show tips turns them off, in any window; a
 * tip shown closes when the person uses the feature it is about.
 */
export function Tips() {
  const { t } = useTranslation('workspace')
  const [shown, setShown] = useState<string | null>(null)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)
  /** The tip asked for or shown, and its moment, while `handle` holds its place. */
  const asked = useRef<{ tip: Tip; moment: TipMoment; session: AppSession } | null>(null)

  const release = useCallback(() => {
    handle.current?.release()
    handle.current = null
    asked.current = null
    setShown(null)
  }, [])

  useEffect(() => {
    let live = true
    let showTips = false
    let checking = false
    /** Moments that came while one was checked, each with when it came; one entry a moment. */
    let queued: Array<NotedTipMoment & { at: number }> = []
    let withdraw: ReturnType<typeof setTimeout> | undefined

    const turnedOff = (policy: { showTips: boolean }) => {
      showTips = policy.showTips
      if (live && !showTips && handle.current) release()
    }
    void refreshNotificationPolicy().then(turnedOff, () => undefined)
    const stopSettings = subscribeDesktopSettingsUpdated((settings) => turnedOff(settings.notifications))

    // Another window may have turned tips off: read the settings again when this one comes back.
    const recheckSettings = () => {
      if (handle.current) void refreshNotificationPolicy().then(turnedOff, () => undefined)
    }
    window.addEventListener('focus', recheckSettings)

    const stopState = subscribeDesktopState((state, cause) => {
      const current = asked.current
      if (!current) return
      // The feature a tip is about used while it shows: the tip has done its work.
      if (state.tips.featuresUsed?.includes(current.tip.feature)) {
        release()
        return
      }
      if (cause !== 'refresh') return
      // Another window's change: a tip still waiting that is no longer due goes.
      if (handle.current && !handle.current.shown && tipDue(current.moment, state, { showTips, session: current.session })?.id !== current.tip.id) {
        release()
        return
      }
      recheckSettings()
    })

    // A tip not shown within the window of its moment is withdrawn.
    const waitForQuiet = () => {
      clearTimeout(withdraw)
      withdraw = setTimeout(() => {
        if (live && handle.current && !handle.current.shown) {
          release()
          next()
        }
      }, TIP_MOMENT_WINDOW_MS)
    }

    const ask = async ({ moment, path }: NotedTipMoment) => {
      const [state, policy, session] = await Promise.all([refreshDesktopState(), refreshNotificationPolicy(), appSession()])
      showTips = policy.showTips
      const tip = tipDue(moment, state, { showTips, session })
      if (!live || !tip || handle.current) return
      if (moment === 'officeFileSaved' && !(await keepsVersions(path))) return
      if (!live || handle.current) return
      asked.current = { tip, moment, session }
      handle.current = requestReservedProactiveSurface(`${SURFACE_ID}:${tip.id}`, {
        // Settings and state read again; stored only if still due: the window that stores it shows it.
        reserve: async () => {
          showTips = (await refreshNotificationPolicy()).showTips
          return claimDesktopState((latest) => (tipDue(moment, latest, { showTips, session })?.id === tip.id ? withTipSeen(latest, tip.id, session.id) : null))
        },
        show: () => {
          if (live) setShown(tip.id)
        },
        decline: () => {
          if (!live) return
          release()
          next()
        },
      })
      waitForQuiet()
    }

    /** Checks the next moment in context, one at a time, while no tip holds a place. */
    function next() {
      if (!live || checking || handle.current) return
      const now = Date.now()
      queued = queued.filter((entry) => now - entry.at < TIP_MOMENT_WINDOW_MS)
      const entry = queued.shift()
      if (!entry) return
      checking = true
      void ask(entry).catch((error: unknown) => console.warn('[tips] could not read the usage state', error)).finally(() => {
        checking = false
        next()
      })
    }

    const stopMoments = subscribeProactiveMoments((happened) => {
      const noted = tipMomentOf(happened)
      if (!noted) return
      // The same moment again (another save of an office file) keeps a waiting tip in context.
      if (handle.current && !handle.current.shown && asked.current?.moment === noted.moment) waitForQuiet()
      if (handle.current) return
      queued = [...queued.filter((entry) => entry.moment !== noted.moment), { ...noted, at: Date.now() }]
      next()
    })

    return () => {
      live = false
      stopSettings()
      stopState()
      stopMoments()
      window.removeEventListener('focus', recheckSettings)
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
