/**
 * AI Chat in a narrow window: its column never asks for more than the pane's least width (so the
 * window does not overflow at 1280px and below), and below 1024px the pane is a drawer over the
 * editor from the right, at most as wide as the window (the whole window at 340px), with its tab
 * bar kept inside the topbar.
 */
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'

import { agentSidebarMinWidth } from '@/features/workspace/lib/workspacePersistence'

const read = (path: string) => readFileSync(resolve(process.cwd(), path), 'utf8')
const app = read('src/app/styles.css')
const pane = read('src/features/workspace/components/WorkspaceAgentPane.css')
const composer = read('src/features/agent/agentComposer.css')

/** The declarations of the rule for `selector` inside the `@media (max-width: 1023px)` blocks of `css`. */
function narrowRule(css: string, selector: string) {
  const media = [...css.matchAll(/@media \(max-width: 1023px\) \{([\s\S]*?)\n\}/g)].map((match) => match[1]).join('\n')
  const start = media.indexOf(`${selector} {`)
  expect(start, `${selector} below 1024px`).toBeGreaterThanOrEqual(0)
  return media.slice(start, media.indexOf('}', start))
}

describe('AI Chat in a narrow window', () => {
  it('gives the pane\'s column the pane\'s least width at every window size', () => {
    const minimums = [...app.matchAll(/minmax\((\d+)px, var\(--workspace-agent-sidebar-width/g)].map((match) => Number(match[1]))
    expect(minimums.length).toBeGreaterThanOrEqual(2)
    expect(new Set(minimums)).toEqual(new Set([agentSidebarMinWidth]))
  })

  it('lets the pane fill its column instead of asking for a width of its own', () => {
    const sidebar = pane.match(/\n\.workspace-agent-sidebar \{([^}]*)\}/)?.[1] ?? ''
    expect(sidebar).toContain('w-full')
    expect(sidebar).toContain('min-w-0')
    expect(sidebar).not.toMatch(/min-w-\[/)
  })

  it('slides over the editor from the right below 1024px, at most as wide as the window', () => {
    const drawer = narrowRule(pane, '.app-shell.is-narrow .document-workspace > .document-right-pane')
    expect(drawer).toContain('position: absolute;')
    expect(drawer).toContain('grid-area: auto;')
    expect(drawer).toContain('right: 0;')
    expect(drawer).toContain('bottom: 0;')
    expect(drawer).toContain('width: min(var(--workspace-agent-sidebar-width, 408px), 100%);')
    expect(drawer).toContain('animation: workspace-agent-drawer-in')
    expect(pane).toMatch(/@keyframes workspace-agent-drawer-in \{\s*from \{\s*transform: translateX\(100%\);/)
    expect(pane).toMatch(/prefers-reduced-motion: reduce\) \{\s*\.app-shell\.is-narrow \.document-workspace > \.document-right-pane \{\s*animation: none;/)
    // No rule stacks the pane under the editor any more.
    expect(pane).not.toMatch(/border-t;/)
  })

  it('keeps the chat\'s tab bar inside the topbar and leaves the drawer without a drag edge', () => {
    const topbar = narrowRule(pane, '.app-shell.is-narrow .app-topbar-chat')
    expect(topbar).toContain('min-width: 0;')
    expect(topbar).toContain('max-width: calc(100% - 2.5rem);')
    expect(topbar).toContain('margin-right: 0;')
    expect(narrowRule(pane, '.app-shell.is-narrow .document-right-pane-resizer')).toContain('display: none;')
  })

  it('shows a chat tab\'s close button whenever the keyboard reaches it, though it hides on other tabs', () => {
    const shown = pane.match(/((?:\.workspace-agent-tab[^{]*,\s*)*\.workspace-agent-tab[^{,]*)\{\s*@apply opacity-100;/)?.[1] ?? ''
    const selectors = shown.split(',').map((selector) => selector.trim())
    expect(selectors).toContain('.workspace-agent-tab:focus-within .workspace-agent-tab-close')
    const close = pane.match(/\n\.workspace-agent-tab-close \{([^}]*)\}/)?.[1] ?? ''
    expect(close).toContain('opacity-0')
    expect(close).toContain('focus-visible:ring-2')
  })

  it('names only the model in a narrow composer, with the rule beside the container it asks about', () => {
    expect(composer).toMatch(/\.agent-ai-composer \{\s*container-type: inline-size;\s*\}\s*@container \(max-width: 26rem\) \{\s*\.agent-model-control__agent\.is-muted,/)
    // The app's stylesheet asks no container about AI Chat's controls.
    expect(app).not.toMatch(/agent-model-control/)
  })
})
