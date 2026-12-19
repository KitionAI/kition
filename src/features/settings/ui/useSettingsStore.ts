import { useCallback, useEffect, useRef, useState } from 'react'
import {
  createDefaultDesktopSettings,
  loadDesktopSettings,
  saveDesktopSettings,
  subscribeDesktopSettingsUpdated,
} from '@/services/desktopSettings'
import type { DesktopSettingsState } from '@/types/desktopSettings'
import { useTranslation } from '@/i18n'

type SettingsChange = (current: DesktopSettingsState) => DesktopSettingsState

type ApplyOptions = {
  /** Wait this long (ms) for the next change before saving: a slider being dragged. */
  delay?: number
  /**
   * What the value does outside the stored settings (the theme on the page, the language, the
   * updater). Runs at once with the new state, and the save waits for it; runs again with the state
   * rolled back to when the save fails. A throw counts as a failed save.
   */
  effect?: (state: DesktopSettingsState) => void | Promise<void>
}

export type SettingsStore = {
  settings: DesktopSettingsState
  loading: boolean
  /** Applies `change` at once and saves it; a failed save rolls it back and shows its error on the row `settingKey`. */
  apply: (settingKey: string, change: SettingsChange, options?: ApplyOptions) => void
  /** The error of the last failed save of the row `settingKey`, if any. */
  errorOf: (settingKey: string) => string | undefined
  /** When the last save succeeded (for the page's "Saved"). */
  savedAt: number | null
  /** Shows settings saved outside the store (a model sync, a secret), unless a change of ours is on its way. */
  adopt: (state: DesktopSettingsState) => void
}

type Pending = {
  settingKey: string
  effect?: ApplyOptions['effect']
  /** The effect's run on the new state, which the save waits for. */
  applied: Promise<void>
}

function runEffect(effect: ApplyOptions['effect'], state: DesktopSettingsState): Promise<void> {
  try {
    return Promise.resolve(effect?.(state))
  } catch (error) {
    return Promise.reject(error)
  }
}

/**
 * The one save model of Settings: every change applies at once and is saved at once (a slider after
 * it settles). Saves run one after another, each saving the latest state, so the last change wins.
 * A failed save shows its error on its row and rolls the value back to what is stored; no toast.
 */
export function useSettingsStore(): SettingsStore {
  const { t } = useTranslation('settings')
  const [settings, setSettings] = useState<DesktopSettingsState>(createDefaultDesktopSettings)
  const [loading, setLoading] = useState(true)
  const [errors, setErrors] = useState<Readonly<Record<string, string>>>({})
  const [savedAt, setSavedAt] = useState<number | null>(null)
  const latest = useRef(settings)
  const mounted = useRef(true)
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const waiting = useRef<Pending | null>(null)
  const saves = useRef<Promise<void>>(Promise.resolve())
  const inFlight = useRef(0)
  const failedMessage = useRef(t('common.saveFailed'))
  failedMessage.current = t('common.saveFailed')

  const show = useCallback((next: DesktopSettingsState) => {
    latest.current = next
    if (mounted.current) setSettings(next)
  }, [])

  const save = useCallback((pending: Pending) => {
    inFlight.current += 1
    saves.current = saves.current.then(async () => {
      try {
        await pending.applied
        await saveDesktopSettings(latest.current)
        if (mounted.current) setSavedAt(Date.now())
      } catch (error) {
        const stored = await loadDesktopSettings().catch(() => null)
        if (stored) {
          show(stored)
          await runEffect(pending.effect, stored).catch(() => {})
        }
        if (mounted.current) {
          const message = error instanceof Error && error.message ? error.message : failedMessage.current
          setErrors((current) => ({ ...current, [pending.settingKey]: message }))
        }
      } finally {
        inFlight.current -= 1
      }
    })
  }, [show])

  const flush = useCallback(() => {
    if (timer.current === null) return
    clearTimeout(timer.current)
    timer.current = null
    const pending = waiting.current
    waiting.current = null
    if (pending) save(pending)
  }, [save])

  useEffect(() => {
    mounted.current = true
    loadDesktopSettings()
      .then((value) => {
        if (mounted.current && inFlight.current === 0 && timer.current === null) show(value)
      })
      .catch(() => {})
      .finally(() => {
        if (mounted.current) setLoading(false)
      })
    // Saved elsewhere (the AI Chat panel, a model sync): show it unless a change of ours is on its way.
    const unsubscribe = subscribeDesktopSettingsUpdated((value) => {
      if (inFlight.current === 0 && timer.current === null) show(value)
    })
    return () => {
      unsubscribe()
      mounted.current = false
      // A change still waiting for its save is saved as the page closes.
      flush()
    }
  }, [flush, show])

  const apply = useCallback((settingKey: string, change: SettingsChange, options: ApplyOptions = {}) => {
    const next = change(latest.current)
    show(next)
    setErrors((current) => {
      if (!(settingKey in current)) return current
      const rest = { ...current }
      delete rest[settingKey]
      return rest
    })
    if (timer.current !== null) {
      clearTimeout(timer.current)
      timer.current = null
      const previous = waiting.current
      if (previous && previous.settingKey !== settingKey) save(previous)
    }
    const applied = runEffect(options.effect, next)
    // A failed effect is reported by the save that waits for it.
    applied.catch(() => {})
    const pending: Pending = { settingKey, effect: options.effect, applied }
    if (options.delay && options.delay > 0) {
      // The value shows while a slider moves; the save waits for it to settle.
      waiting.current = pending
      timer.current = setTimeout(() => {
        timer.current = null
        const ready = waiting.current
        waiting.current = null
        if (ready) save(ready)
      }, options.delay)
      return
    }
    save(pending)
  }, [save, show])

  const errorOf = useCallback((settingKey: string) => errors[settingKey], [errors])

  const adopt = useCallback((state: DesktopSettingsState) => {
    if (inFlight.current === 0 && timer.current === null) show(state)
  }, [show])

  return { settings, loading, apply, errorOf, savedAt, adopt }
}
