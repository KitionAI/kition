import { useEffect, useState } from 'react'

/**
 * `active`, but only once it has lasted `delayMs`: a loading indicator that a quick action never
 * flashes (docs/product-ui-style.md, "Interaction rules"). It turns off at once.
 */
export function useDelayedFlag(active: boolean, delayMs: number): boolean {
  const [shown, setShown] = useState(false)
  useEffect(() => {
    if (!active) {
      setShown(false)
      return
    }
    const timer = window.setTimeout(() => setShown(true), delayMs)
    return () => window.clearTimeout(timer)
  }, [active, delayMs])
  return active && shown
}
