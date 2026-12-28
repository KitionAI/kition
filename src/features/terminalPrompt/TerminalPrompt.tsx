import { useCallback, useEffect, useRef, useState } from 'react'
import { NoticeCard } from '@kition/tessera/ui'
import { aiApps, answerInTerminal, type AppsState } from '@/api/apps'
import { requestReservedProactiveSurface, type ProactiveSurfaceHandle } from '@/features/proactive/public'
import { openSettings } from '@/features/settings/public'
import { useTranslation } from '@/i18n'
import { notify } from '@/lib/notify'

const SURFACE_ID = 'terminal-prompt'
/** How often it is looked whether the command is in place yet, and how many times (ms). */
export const LOOK_AGAIN_MS = 3000
const LOOKS = 20

/** Whether to ask: the command is there, no terminal finds a `kition`, and the person was not asked yet. */
function due({ command, typed, inTerminal }: AppsState): boolean {
  return command.state === 'placed' && typed === 'none' && inTerminal?.state === 'unasked'
}

/**
 * Asks once, at a quiet moment through the proactive gate, whether a terminal is to find the `kition`
 * command that Kition brings. Yes adds it for this person, without a password; no and × are the same
 * answer. The runtime keeps the answer, for every window and every later start; Settings, AI apps changes
 * it. Someone who has a `kition` in their terminal already is not asked.
 */
export function TerminalPrompt() {
  const { t } = useTranslation('workspace')
  const [open, setOpen] = useState(false)
  const handle = useRef<ProactiveSurfaceHandle | null>(null)

  const close = useCallback(() => {
    handle.current?.release()
    handle.current = null
    setOpen(false)
  }, [])

  useEffect(() => {
    if (!window.__KITION_DESKTOP__?.oneInstall) return
    let live = true
    let timer: ReturnType<typeof setTimeout> | undefined
    // Quietly: Kition works without it, and Settings says what is wrong with the command.
    const look = async (left: number) => {
      const state = await aiApps().catch(() => null)
      if (!live) return
      if ((!state || state.command.state === 'placing') && left > 0) {
        timer = setTimeout(() => void look(left - 1), LOOK_AGAIN_MS)
        return
      }
      if (!state || !due(state)) return
      handle.current = requestReservedProactiveSurface(SURFACE_ID, {
        // Another window may have asked meanwhile.
        reserve: async () => due(await aiApps()) && live,
        show: () => setOpen(true),
        decline: () => {
          if (live) close()
        },
      })
    }
    void look(LOOKS)
    return () => {
      live = false
      clearTimeout(timer)
      close()
    }
  }, [close])

  // Answered in another window: the card goes here, too.
  useEffect(() => {
    if (!open) return
    const refresh = () => {
      aiApps().then((state) => {
        if (!due(state)) close()
      }, () => {})
    }
    window.addEventListener('focus', refresh)
    return () => window.removeEventListener('focus', refresh)
  }, [open, close])

  if (!open) return null
  const answer = (enabled: boolean) => {
    close()
    answerInTerminal(enabled).then(
      ({ inTerminal }) => {
        // Another window may have answered first.
        if (enabled && inTerminal?.state === 'on') notify.success(t('terminalPrompt.done'))
      },
      () => {
        if (enabled) notify.error(t('terminalPrompt.failed'), { action: { label: t('terminalPrompt.settings'), onClick: () => openSettings({ page: 'apps' }) } })
      },
    )
  }
  return (
    <NoticeCard
      title={t('terminalPrompt.title')}
      primary={{ label: t('terminalPrompt.enable'), onClick: () => answer(true) }}
      secondary={{ label: t('terminalPrompt.no'), onClick: () => answer(false) }}
      onClose={() => answer(false)}
      testId="terminal-prompt"
    >
      {t('terminalPrompt.body')}
    </NoticeCard>
  )
}
