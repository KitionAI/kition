import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ChecklistProgress } from '@/features/checklist/public'
import { shortcutLabel } from '@/lib/shortcutLabel'

const mocks = vi.hoisted(() => ({
  recordChecklistItem: vi.fn(),
  runHelpAction: vi.fn(() => true),
  goToChecklistItem: vi.fn(),
}))
vi.mock('@/services/desktopState', () => ({ recordChecklistItem: mocks.recordChecklistItem }))
vi.mock('@/features/extensions/public', () => ({ useExtensionPaletteItems: () => [] }))
vi.mock('@/features/support/public', () => ({ runHelpAction: mocks.runHelpAction }))
vi.mock('@/features/checklist/public', () => ({ useGoToChecklistItem: () => mocks.goToChecklistItem }))
// The person moved two shortcuts away from their defaults.
vi.mock('@/features/settings/public', () => ({
  useAppShortcuts: () => ({ commandPalette: 'Mod+K', newDocument: 'Mod+N', openWorkspace: 'Mod+Alt+W', help: 'Mod+Shift+H' }),
  useSettingsPaletteItems: () => [
    { key: 'settings.general', title: 'Settings: General', hint: 'Language', target: { page: 'general' } },
    { key: 'settings.help', title: 'Settings: Help & feedback', hint: 'Help', target: { page: 'help' } },
  ],
}))

import { CommandPalette } from './CommandPalette'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const checklist: ChecklistProgress = {
  items: [],
  remaining: [{ id: 'editAndSave' }, { id: 'commandPalette' }, { id: 'history' }],
  done: 3,
  total: 6,
  hidden: false,
}

let container: HTMLDivElement
let root: Root | null = null

async function open(extra: Record<string, unknown> = {}) {
  const props = { onClose: vi.fn(), onOpenSettings: vi.fn(), onHelpAction: vi.fn(), onNewWorkspace: vi.fn(), checklist, ...extra }
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(CommandPalette, props))
  })
  return props
}

const row = (command: string) => container.querySelector<HTMLButtonElement>(`[data-command="${command}"]`)
const keys = (command: string) => row(command)?.querySelector('kbd')?.textContent ?? null

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  vi.clearAllMocks()
})

describe('the command palette: Help, Getting Started and New workspace', () => {
  it('lists Help after Navigation: every row of the Help menu, then the Getting Started items still to do', async () => {
    await open()
    const groups = Array.from(container.querySelectorAll('[role="group"]')).map((group) => group.getAttribute('aria-label'))
    expect(groups).toEqual(['Navigation', 'Help', 'Settings'])
    const help = Array.from(container.querySelectorAll('[data-testid="command-palette-group-help"] [data-command]')).map((each) => each.getAttribute('data-command'))
    expect(help).toEqual([
      'help.sendFeedback',
      'help.keyboardShortcuts',
      'help.checkForUpdates',
      'help.documentation',
      'help.changelog',
      'community:discord',
      'community:reddit',
      'community:github',
      'community:sponsor',
      'help.gettingStarted',
      'help.reopenOnboarding',
      'help.gettingStarted.editAndSave',
      'help.gettingStarted.history',
    ])
    expect(row('help.gettingStarted.editAndSave')?.textContent).toContain('Getting Started: Edit and save a document')
    expect(row('community:github')?.textContent).toContain('Star Kition on GitHub')
    expect(row('community:sponsor')?.textContent).toContain('Sponsor Kition')
    expect(row('help.reopenOnboarding')?.textContent).toContain('Reopen Onboarding…')
  })

  it('shows each command with the shortcut the person has for it now', async () => {
    await open()
    expect(keys('newWorkspace')).toBe(shortcutLabel('Mod+Alt+W'))
    expect(keys('settings.help')).toBe(shortcutLabel('Mod+Shift+H'))
    expect(keys('settings.general')).toBe(shortcutLabel('Mod+,'))
    expect(keys('settings')).toBe(shortcutLabel('Mod+,'))
    expect(keys('help.sendFeedback')).toBeNull()
  })

  it('writes the palette\'s keys in the header\'s tooltip as this keyboard shows them', async () => {
    await open()
    expect(container.querySelector('header span[title]')?.getAttribute('title')).toBe(
      `${shortcutLabel('Mod+K')} opens the palette; inside a kit editor, press ${shortcutLabel('Mod+.')}`,
    )
  })

  it('runs each as the Help menu runs its row, closing the palette first', async () => {
    const props = await open()
    const rows = [
      'help.sendFeedback', 'help.keyboardShortcuts', 'help.checkForUpdates', 'help.documentation', 'help.changelog',
      'community:discord', 'community:reddit', 'community:github', 'community:sponsor', 'help.gettingStarted', 'help.reopenOnboarding',
    ]
    for (const action of rows) {
      await act(async () => row(action)?.click())
      expect(props.onHelpAction).toHaveBeenLastCalledWith(action)
    }
    expect(props.onOpenSettings).not.toHaveBeenCalled()
    await act(async () => row('help.gettingStarted.history')?.click())
    expect(mocks.goToChecklistItem).toHaveBeenCalledWith('history')
    await act(async () => row('newWorkspace')?.click())
    expect(props.onNewWorkspace).toHaveBeenCalledOnce()
    expect(props.onClose).toHaveBeenCalledTimes(rows.length + 2)
    expect(mocks.recordChecklistItem).toHaveBeenCalledTimes(rows.length + 2)
  })

  it('finds them by what is typed', async () => {
    await open()
    const input = container.querySelector<HTMLInputElement>('[data-testid="command-palette-input"]')!
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, 'send feedback')
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(Array.from(container.querySelectorAll('[data-command]')).map((each) => each.getAttribute('data-command'))).toEqual(['help.sendFeedback'])
  })

  it('offers no New workspace and no Getting Started item where the window has none', async () => {
    await open({ onNewWorkspace: undefined, checklist: null })
    expect(row('newWorkspace')).toBeNull()
    expect(container.querySelector('[data-command^="help.gettingStarted."]')).toBeNull()
    expect(row('help.gettingStarted')).not.toBeNull()
  })
})
