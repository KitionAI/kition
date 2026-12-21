import { useCallback, useEffect, useRef, useState } from 'react'
import { StarIcon } from '@kition/tessera/icons/react'
import { NoticeCard } from '@kition/tessera/ui'
import { requestReservedProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { useTranslation } from '@/i18n'
import { registerDesktopMenuHandler } from '@/services/desktopClient/runtime'
import { claimDesktopState, firstSessionAfterUpdate, refreshDesktopState, subscribeDesktopState } from '@/services/desktopState'
import {
  completeStarPrompt,
  HELP_MENU_STARRED_ACTION,
  starAnswerUnstored,
  starKitionOnGitHub,
  storeUnstoredStarAnswer,
} from './starPromptActions'
import {
  isValueMoment,
  starPromptDue,
  withStarPromptAskGivenBack,
  withStarPromptAsked,
  type StarPromptAsk,
} from './starPromptRules'

const SURFACE_ID = 'star-prompt'

/**
 * How long after a value moment the card may still show: it asks right after a save or a clean
 * agent task, or waits for the next one, never minutes later out of context. Each value moment
 * while it waits starts the time again. It holds until the card shows, the ask stored or not.
 */
export const VALUE_MOMENT_WINDOW_MS = 30_000

/** One request for the card, from its value moment until it closes. */
type Request = {
  /** Its place in the proactive gate (absent only while the gate takes the request). */
  handle?: ProactiveSurfaceHandle
  /** The ask this window stored for it while the card has not shown: given back if it never does. */
  ask: StarPromptAsk | null
  /** Whether the card showed. */
  shown: boolean
  /** Until when the card may show (ms since the epoch). */
  until: number
}

/** Gives back an ask whose card never showed; it is tried once. */
function giveBack(ask: StarPromptAsk) {
  claimDesktopState((state) => withStarPromptAskGivenBack(state, ask)).catch((error: unknown) => {
    console.warn('[star-prompt] could not give back an ask that never showed', error)
  })
}

/**
 * The GitHub star prompt: after real use (`starPromptDue`), right after a value moment, at a quiet
 * moment through the proactive gate, and never in the first session after an update, a card in the
 * window's bottom-right corner asks for a star. Before the card shows, the ask is stored on the
 * state read again (`claimDesktopState`), and the card shows only if this window stored it: of two
 * windows, one asks. Right before it shows, the state is read again: a prompt answered meanwhile
 * shows nothing. A card not shown within the window of its value moment never shows, and an ask
 * stored for it is given back. Later, × and Escape only close it. When another window's change is
 * read (`refresh`), a card asked for here goes if the prompt was answered, and a request not yet
 * given its place goes if the prompt is no longer due. Everything it decides on stays on this
 * computer. It also takes the Help menu's "Star Kition on GitHub" as an answer.
 */
export function StarPrompt({ appVersion }: { appVersion: string }) {
  const { t } = useTranslation('workspace')
  const [open, setOpen] = useState(false)
  const request = useRef<Request | null>(null)

  const close = useCallback(() => {
    const closed = request.current
    request.current = null
    closed?.handle?.release()
    setOpen(false)
  }, [])

  useEffect(() => registerDesktopMenuHandler(({ action }) => {
    if (action === HELP_MENU_STARRED_ACTION) void completeStarPrompt()
  }), [])

  useEffect(() => {
    let live = true
    // Unknown until the stored version is read: no ask before that.
    let afterUpdate = true
    let expire: ReturnType<typeof setTimeout> | undefined
    void firstSessionAfterUpdate(appVersion).then((value) => {
      afterUpdate = value
    })
    // An answer this window could not store before is tried again.
    storeUnstoredStarAnswer()

    // The request goes without its card; an ask stored for it is given back.
    const withdraw = (mine: Request) => {
      if (request.current !== mine) return
      close()
      if (mine.ask) giveBack(mine.ask)
    }

    // A request not shown within the window of its value moment is withdrawn.
    const keepInContext = (mine: Request) => {
      mine.until = Date.now() + VALUE_MOMENT_WINDOW_MS
      clearTimeout(expire)
      expire = setTimeout(() => {
        if (live && !mine.shown) withdraw(mine)
      }, VALUE_MOMENT_WINDOW_MS)
    }
    const current = (mine: Request) => live && request.current === mine && Date.now() <= mine.until

    // Read again, then stored only if it is still due: the window that stores the ask shows the card.
    const reserve = async (mine: Request) => {
      await refreshDesktopState()
      const now = new Date()
      if (!current(mine)) return false
      const claimed: { ask: StarPromptAsk | null } = { ask: null }
      const stored = await claimDesktopState((latest) => {
        if (!starPromptDue(latest, now)) return null
        const asked = withStarPromptAsked(latest, now)
        claimed.ask = { before: latest.starPrompt, after: asked.starPrompt }
        return asked
      })
      if (!stored || !claimed.ask) return false
      if (!current(mine)) {
        giveBack(claimed.ask)
        return false
      }
      mine.ask = claimed.ask
      return true
    }

    // At a quiet moment after the reservation: read again, and show only if still unanswered and in time.
    const display = async (mine: Request) => {
      let latest
      try {
        latest = await refreshDesktopState()
      } catch (error) {
        console.warn('[star-prompt] could not read the usage state before showing', error)
        withdraw(mine)
        return
      }
      if (request.current !== mine) return
      if (!live || latest.starPrompt.completed || Date.now() > mine.until) {
        withdraw(mine)
        return
      }
      mine.shown = true
      mine.ask = null
      clearTimeout(expire)
      setOpen(true)
    }

    const stop = subscribeDesktopState((state, cause) => {
      storeUnstoredStarAnswer()
      const mine = request.current
      // Answered here or elsewhere (Settings › About, the Help menu, another window): the card goes.
      if (state.starPrompt.completed || starAnswerUnstored()) {
        if (mine) close()
        return
      }
      // Not given its place yet, and another window asked meanwhile: this one's request goes.
      if (mine && mine.handle?.shown !== true && !starPromptDue(state, new Date())) {
        close()
        return
      }
      if (!isValueMoment(cause) || afterUpdate) return
      if (mine) {
        if (!mine.shown) keepInContext(mine)
        return
      }
      if (!starPromptDue(state, new Date())) return
      const next: Request = { ask: null, shown: false, until: 0 }
      request.current = next
      keepInContext(next)
      next.handle = requestReservedProactiveSurface(SURFACE_ID, {
        reserve: () => reserve(next),
        show: () => {
          void display(next)
        },
        decline: () => {
          if (request.current === next) close()
        },
      })
    })

    return () => {
      live = false
      stop()
      clearTimeout(expire)
      const mine = request.current
      if (mine && !mine.shown && mine.ask) giveBack(mine.ask)
      close()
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
