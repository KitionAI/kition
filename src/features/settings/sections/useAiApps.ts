import { useCallback, useEffect, useRef, useState } from 'react'
import { aiApps, retryAppsCommand, setAppsCommand, setInTerminal, type AppsProblem, type AppsState } from '@/api/apps'
import type { RequestError } from '@/api/request'

/** How often the state is read while the command is being put in place (ms). */
const POLL_MS = 1000

/** Why the command refused a change, when the answer says it by its kind. */
function refusalOf(error: unknown): AppsProblem | null {
  const answer = (error as RequestError | undefined)?.response?.data as { data?: AppsProblem | null } | undefined
  return answer?.data?.kind ? answer.data : null
}

export type AiAppsStore = {
  /** `null` until it was read. */
  state: AppsState | null
  /** It could not be read the last time: `state` is what was read before, if anything was. */
  failed: boolean
  /** What the person asked for and is not answered yet: the command on, or off. */
  wanted: boolean | null
  /** Why the last change was refused; a text when no answer of the command says it. */
  refused: AppsProblem | string | null
  /** The same of the command in the person's terminals. */
  terminal: { wanted: boolean | null; refused: AppsProblem | string | null }
  refresh: () => void
  retry: () => Promise<void>
  setEnabled: (enabled: boolean) => Promise<void>
  setTerminal: (enabled: boolean) => Promise<void>
}

/**
 * The AI apps on this computer and the `kition` command. The person runs an app's line in a terminal
 * and comes back, so they are read again when the window gets the focus back.
 */
export function useAiApps(): AiAppsStore {
  const [state, setState] = useState<AppsState | null>(null)
  const [failed, setFailed] = useState(false)
  const [wanted, setWanted] = useState<boolean | null>(null)
  const [refused, setRefused] = useState<AppsProblem | string | null>(null)
  const [terminal, showTerminal] = useState<AiAppsStore['terminal']>({ wanted: null, refused: null })
  // Answers may come in another order than they were asked for: an older one never replaces a newer.
  const asked = useRef(0)
  const shown = useRef(0)
  const changing = useRef(false)
  const mounted = useRef(true)

  const take = useCallback(async (ask: () => Promise<AppsState>) => {
    const turn = asked.current += 1
    const next = await ask()
    if (!mounted.current || turn < shown.current) return
    shown.current = turn
    setState(next)
    setFailed(false)
  }, [])

  const refresh = useCallback(() => {
    // A change answers with the state after it. What is read while it is made may be from before.
    if (changing.current) return
    const turn = asked.current + 1
    void take(aiApps).catch(() => {
      if (mounted.current && turn > shown.current) setFailed(true)
    })
  }, [take])

  const change = useCallback(async (enabled: boolean, ask: () => Promise<AppsState>) => {
    if (changing.current) return
    changing.current = true
    setRefused(null)
    setWanted(enabled)
    let done = false
    try {
      await take(ask)
      done = true
    } catch (error) {
      if (mounted.current) setRefused(refusalOf(error) ?? (error instanceof Error ? error.message : String(error)))
    } finally {
      changing.current = false
      if (mounted.current) setWanted(null)
    }
    // The command may be off although not all of it could be deleted.
    if (!done && !enabled && mounted.current) refresh()
  }, [take, refresh])

  // Of a command that is turned off it is taking it away that is tried again.
  const off = Boolean(state?.command.offBy)
  const retry = useCallback(() => change(!off, retryAppsCommand), [change, off])
  const setEnabled = useCallback((enabled: boolean) => change(enabled, () => setAppsCommand(enabled)), [change])

  useEffect(() => {
    mounted.current = true
    refresh()
    window.addEventListener('focus', refresh)
    return () => {
      mounted.current = false
      window.removeEventListener('focus', refresh)
    }
  }, [refresh])

  const setTerminal = useCallback(async (enabled: boolean) => {
    if (changing.current) return
    changing.current = true
    showTerminal({ wanted: enabled, refused: null })
    let refused: AiAppsStore['terminal']['refused'] = null
    try {
      await take(() => setInTerminal(enabled))
    } catch (error) {
      refused = refusalOf(error) ?? (error instanceof Error ? error.message : String(error))
    } finally {
      changing.current = false
      if (mounted.current) showTerminal({ wanted: null, refused })
    }
  }, [take])

  const placing = state?.command.state === 'placing'
  useEffect(() => {
    if (!placing) return
    const timer = window.setInterval(refresh, POLL_MS)
    return () => window.clearInterval(timer)
  }, [placing, refresh])

  return { state, failed, wanted, refused, terminal, refresh, retry, setEnabled, setTerminal }
}
