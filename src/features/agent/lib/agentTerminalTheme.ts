/**
 * The colors of an agent's terminal, from Kition's own tokens, and the watch that follows a switch between light and
 * dark: Display settings (and the system, on Auto) swap the scheme on the root, its `dark` class and
 * `data-desktop-theme`, and the terminal takes the new colors without a restart.
 */

/** The colors xterm draws with; one it lacks is xterm's own. */
export type AgentTerminalTheme = {
  background?: string
  foreground?: string
  cursor?: string
  selectionBackground?: string
}

/**
 * A color token (an HSL channel triple, src/app/styles.css) as a color xterm reads: resolved to `rgb(...)` where the
 * page computes it, else `hsl(...)` from the triple; nothing when the token is not set.
 */
function tokenColor(token: string) {
  const probe = document.createElement('span')
  probe.style.color = `hsl(var(${token}))`
  document.body.appendChild(probe)
  const computed = getComputedStyle(probe).color
  probe.remove()
  // A page that cannot resolve the variable answers it as written.
  if (computed && !computed.includes('var(')) return computed
  const channels = getComputedStyle(document.documentElement).getPropertyValue(token).trim()
  return channels ? `hsl(${channels})` : undefined
}

/** The terminal's colors in the scheme Kition shows now: the card it sits in, its text, and the selection. */
export function agentTerminalTheme(): AgentTerminalTheme {
  const theme: AgentTerminalTheme = {
    background: tokenColor('--card'),
    foreground: tokenColor('--foreground'),
    cursor: tokenColor('--foreground'),
    selectionBackground: tokenColor('--accent'),
  }
  return Object.fromEntries(Object.entries(theme).filter(([, value]) => value)) as AgentTerminalTheme
}

/**
 * Calls `changed` with the terminal's colors each time they differ from the last ones, starting from `current`, the
 * colors it opened with. Answers the function that stops watching.
 */
export function watchAgentTerminalTheme(current: AgentTerminalTheme, changed: (theme: AgentTerminalTheme) => void) {
  let last = JSON.stringify(current)
  const observer = new MutationObserver(() => {
    const theme = agentTerminalTheme()
    const key = JSON.stringify(theme)
    if (key === last) return
    last = key
    changed(theme)
  })
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'data-desktop-theme'] })
  return () => observer.disconnect()
}
