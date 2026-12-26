import { useCallback, useEffect, useRef, useState } from 'react'
import { installKitProgram, kitPrograms, removeKitProgram, type KitsProgram, type KitsPrograms } from '@/api/kits'

/** How often the state is read while a program is on its way (ms). */
const POLL_MS = 500

/** A program is on its way: it waits for others, or its bytes come. */
function isComing(program: KitsProgram) {
  return program.state === 'waiting' || program.state === 'downloading'
}

/** Whether a download would get `program`, or a newer one than it has. */
export function canInstall(program: KitsProgram) {
  return program.downloadSize !== null && ['absent', 'outdated', 'failed'].includes(program.state)
}

export type KitProgramsStore = {
  /** What is on this computer; `null` until it was read. */
  state: KitsPrograms | null
  /** It could not be read. */
  failed: boolean
  /** Why the last change of a kit was refused, by its name. */
  refused: Readonly<Record<string, string>>
  refresh: () => void
  install: (kits: readonly string[]) => Promise<void>
  remove: (kit: string) => Promise<void>
}

/**
 * The kits' programs on this computer. They are the `kition` command line's too, so they are read again
 * when the window gets the focus back, and twice a second while one is on its way.
 */
export function useKitPrograms(): KitProgramsStore {
  const [state, setState] = useState<KitsPrograms | null>(null)
  const [failed, setFailed] = useState(false)
  const [refused, setRefused] = useState<Readonly<Record<string, string>>>({})
  // Answers may come in another order than they were asked for: an older one never replaces a newer.
  const asked = useRef(0)
  const shown = useRef(0)
  const mounted = useRef(true)

  const take = useCallback(async (ask: () => Promise<KitsPrograms>) => {
    const turn = asked.current += 1
    const next = await ask()
    if (!mounted.current || turn < shown.current) return
    shown.current = turn
    setState(next)
    setFailed(false)
  }, [])

  const refresh = useCallback(() => {
    void take(kitPrograms).catch(() => {
      if (mounted.current) setFailed(true)
    })
  }, [take])

  const change = useCallback(async (kit: string, ask: (kit: string) => Promise<KitsPrograms>) => {
    setRefused(({ [kit]: _, ...others }) => others)
    try {
      await take(() => ask(kit))
    } catch (error) {
      if (mounted.current) setRefused((all) => ({ ...all, [kit]: error instanceof Error ? error.message : String(error) }))
    }
  }, [take])

  const install = useCallback(async (kits: readonly string[]) => {
    for (const kit of kits) await change(kit, installKitProgram)
  }, [change])
  const remove = useCallback((kit: string) => change(kit, removeKitProgram), [change])

  useEffect(() => {
    mounted.current = true
    refresh()
    window.addEventListener('focus', refresh)
    return () => {
      mounted.current = false
      window.removeEventListener('focus', refresh)
    }
  }, [refresh])

  // After a failed read too: the runtime may be back before anything else asks.
  const coming = state?.kits.some(isComing) ?? false
  useEffect(() => {
    if (!coming) return
    const timer = window.setInterval(refresh, POLL_MS)
    return () => window.clearInterval(timer)
  }, [coming, refresh])

  return { state, failed, refused, refresh, install, remove }
}
