import { useEffect, type RefObject } from 'react'
import type { SettingsPageTarget } from './settingsShell'

/** How long a found row stays tinted (ms). */
export const ROW_TINT_MS = 3000

/** How long to wait for the row to render (a page loading its settings, a section opening) (ms). */
const WAIT_MS = 10_000

const CONTROL = 'input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), button:not([disabled]), [tabindex]:not([tabindex="-1"])'

function reducedMotion(): boolean {
  if (document.documentElement.dataset.reduceMotion === '1') return true
  return typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

/** The row's own control (the chosen segment of a segmented control), not its Reset; else the row itself. */
function controlOf(row: HTMLElement): HTMLElement {
  const box = row.querySelector<HTMLElement>('.settings-row-control')
  const controls = Array.from(box?.querySelectorAll<HTMLElement>(CONTROL) ?? [])
    .filter((element) => !element.closest('.settings-row-reset') && !element.matches(':disabled'))
  const chosen = controls.find((element) => element.getAttribute('aria-checked') === 'true' || element.getAttribute('aria-pressed') === 'true')
  const control = chosen ?? controls[0]
  if (control) return control
  row.tabIndex = -1
  return row
}

/**
 * Shows the row `request.row` once it is rendered inside `container`: scrolls it into view, gives its
 * control the keyboard and tints it for `ROW_TINT_MS` (the tint does not fade under reduced motion).
 * A press or a key anywhere before the row is there means the person went on: it is still tinted, but
 * neither scrolled to nor focused.
 */
export function useRevealSettingsRow(container: RefObject<HTMLElement | null>, request: SettingsPageTarget | null) {
  useEffect(() => {
    const root = container.current
    const key = request?.row
    if (!root || !key) return
    let movedOn = false
    const onInput = () => { movedOn = true }
    document.addEventListener('pointerdown', onInput, true)
    document.addEventListener('keydown', onInput, true)
    let observer: MutationObserver | null = null
    let tinted: HTMLElement | null = null
    let tintTimer: number | undefined
    const stopWaiting = () => {
      observer?.disconnect()
      observer = null
      document.removeEventListener('pointerdown', onInput, true)
      document.removeEventListener('keydown', onInput, true)
    }
    const waitTimer = window.setTimeout(stopWaiting, WAIT_MS)

    function reveal(): boolean {
      const row = Array.from(root!.querySelectorAll<HTMLElement>('[data-setting-key]')).find((element) => element.dataset.settingKey === key)
      if (!row) return false
      stopWaiting()
      window.clearTimeout(waitTimer)
      tinted = row
      row.dataset.searchTarget = 'true'
      tintTimer = window.setTimeout(() => {
        delete row.dataset.searchTarget
        tinted = null
      }, ROW_TINT_MS)
      if (!movedOn) {
        row.scrollIntoView?.({ block: 'center', behavior: reducedMotion() ? 'auto' : 'smooth' })
        controlOf(row).focus({ preventScroll: true })
      }
      return true
    }

    if (!reveal()) {
      observer = new MutationObserver(() => { reveal() })
      observer.observe(root, { childList: true, subtree: true })
    }
    return () => {
      stopWaiting()
      window.clearTimeout(waitTimer)
      window.clearTimeout(tintTimer)
      if (tinted) delete tinted.dataset.searchTarget
    }
  }, [container, request])
}
