import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import enWorkspace from '@/i18n/locales/en-US/workspace.json'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const STORAGE_KEY = 'kition.desktop.state.v1'

type Modules = {
  checklist: typeof import('./public')
  state: typeof import('@/services/desktopState')
}

/** The checklist and the usage state, fresh: the state is read from what `stored` holds. */
async function load(stored: Record<string, unknown> | null): Promise<Modules> {
  vi.resetModules()
  window.localStorage.clear()
  if (stored) window.localStorage.setItem(STORAGE_KEY, JSON.stringify(stored))
  return { checklist: await import('./public'), state: await import('@/services/desktopState') }
}

const done = (items: string[]) => ({ onboarding: { checklist: Object.fromEntries(items.map((item) => [item, '2026-12-20T09:00:00.000Z'])) } })

let container: HTMLDivElement
let root: Root | null = null

async function render(element: React.ReactElement) {
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(element)
  })
  await act(async () => new Promise((resolve) => setTimeout(resolve, 0)))
}

const card = () => container.querySelector('[data-testid="getting-started-checklist"]')
const itemIds = () => Array.from(container.querySelectorAll('[data-testid^="getting-started-item-"]')).map((item) => item.getAttribute('data-testid')!.replace('getting-started-item-', ''))

beforeEach(() => window.localStorage.clear())

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
})

describe('the Getting Started checklist on the workspace home', () => {
  it('lists the items still to do, each in plain words, with the progress', async () => {
    const { checklist } = await load(done(['openFile', 'commandPalette']))
    await render(createElement(checklist.GettingStartedChecklist))

    expect(card()?.querySelector('h2')?.textContent).toBe('Getting started')
    expect(card()?.textContent).toContain('2 of 6 done')
    expect(itemIds()).toEqual(['editAndSave', 'agentChange', 'history', 'secondKind'])
    expect(container.querySelector('[data-testid="getting-started-item-history"] strong')?.textContent)
      .toBe(enWorkspace.checklist.items.history.title)
    const bar = container.querySelector('[role="progressbar"]')
    expect(bar?.getAttribute('aria-valuenow')).toBe('2')
    expect(bar?.getAttribute('aria-valuemax')).toBe('6')
  })

  it('takes the person where an item is done when they pick it', async () => {
    const { checklist } = await load(null)
    await render(createElement(checklist.GettingStartedChecklist))
    const asked: string[] = []
    const stop = checklist.onChecklistGo((item) => {
      asked.push(item)
      return true
    })
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="getting-started-item-commandPalette"]')?.click())
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="getting-started-item-history"]')?.click())
    stop()
    expect(asked).toEqual(['commandPalette', 'history'])
  })

  it('checks an item off as soon as the person does it', async () => {
    const { checklist, state } = await load(null)
    await render(createElement(checklist.GettingStartedChecklist))
    expect(itemIds()).toHaveLength(6)
    await act(async () => void (await state.recordChecklistItem('history')))
    expect(itemIds()).not.toContain('history')
    expect(card()?.textContent).toContain('1 of 6 done')
  })

  it("checks off what the person did in another window once this one reads the state again", async () => {
    const { checklist, state } = await load(done(['openFile']))
    await render(createElement(checklist.GettingStartedChecklist))
    expect(itemIds()).toContain('history')
    // Another window stores its milestone (the web preview's store, a newer revision).
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...done(['openFile', 'history']), revision: 5 }))
    await act(async () => void (await state.refreshDesktopState()))
    expect(itemIds()).not.toContain('history')
    expect(card()?.textContent).toContain('2 of 6 done')
  })

  it('hides with Hide checklist, and shows again with what was done kept', async () => {
    const { checklist, state } = await load(done(['openFile']))
    await render(createElement(checklist.GettingStartedChecklist))
    await act(async () => container.querySelector<HTMLButtonElement>('[data-testid="getting-started-checklist-hide"]')?.click())
    await vi.waitFor(() => expect(card()).toBeNull())
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY)!).onboarding.checklistHiddenAt).toEqual(expect.any(String))

    await act(async () => void (await state.setChecklistHidden(false)))
    expect(card()).not.toBeNull()
    expect(itemIds()).not.toContain('openFile')
    expect(card()?.textContent).toContain('1 of 6 done')
  })

  it('shows nothing once every item is done', async () => {
    const { checklist, state } = await load(done([...(await import('@/services/desktopState')).CHECKLIST_ITEMS]))
    await render(createElement(checklist.GettingStartedChecklist))
    expect(card()).toBeNull()
    expect(state.desktopStateSnapshot()?.onboarding.checklistHiddenAt).toBeUndefined()
  })

  it('has every item in every locale', () => {
    const locales = import.meta.glob<{ default: { checklist: { items: Record<string, { title: string; description: string }> } } }>('@/i18n/locales/*/workspace.json', { eager: true })
    expect(Object.keys(locales)).toHaveLength(6)
    for (const [path, locale] of Object.entries(locales)) {
      for (const item of ['openFile', 'editAndSave', 'commandPalette', 'agentChange', 'history', 'secondKind']) {
        expect(locale.default.checklist.items[item]?.title, `${path} ${item}`).toBeTruthy()
        expect(locale.default.checklist.items[item]?.description, `${path} ${item}`).toBeTruthy()
      }
    }
  })
})

describe('the Help menu', () => {
  function Menu({ use }: { use: () => void }) {
    use()
    return null
  }

  it('names Getting Started with the progress, and Reopen Onboarding', async () => {
    const SetMenuLabels = vi.fn(async () => undefined)
    const { checklist, state } = await load(done(['openFile', 'editAndSave', 'history']))
    window.kitionDesktop = { SetMenuLabels } as never
    await render(createElement(Menu, { use: checklist.useChecklistHelpMenu }))
    await vi.waitFor(() => expect(SetMenuLabels).toHaveBeenLastCalledWith(expect.objectContaining({ 'help.gettingStarted': 'Getting Started (3 of 6)', 'help.reopenOnboarding': 'Reopen Onboarding…' })))

    await act(async () => void (await state.recordChecklistItem('commandPalette')))
    await vi.waitFor(() => expect(SetMenuLabels).toHaveBeenLastCalledWith(expect.objectContaining({ 'help.gettingStarted': 'Getting Started (4 of 6)', 'help.reopenOnboarding': 'Reopen Onboarding…' })))
  })
})
