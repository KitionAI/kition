import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@/services/desktop', () => ({ openExternalURL: vi.fn(async () => true) }))
vi.mock('@/features/support/public', () => ({ SupportAndTrustSettings: () => null }))
vi.mock('@/features/updates/public', () => ({ useUpdateState: () => ({ phase: 'unsupported' }) }))

type Loaded = {
  openExternalURL: typeof import('@/services/desktop')['openExternalURL']
  state: typeof import('@/services/desktopState')
  AboutSettings: typeof import('./AboutSettings')['AboutSettings']
}

/** A fresh window: the usage state is read from storage again. */
async function load(): Promise<Loaded> {
  vi.resetModules()
  const [desktop, state, about] = await Promise.all([import('@/services/desktop'), import('@/services/desktopState'), import('./AboutSettings')])
  return { openExternalURL: desktop.openExternalURL, state, AboutSettings: about.AboutSettings }
}

Object.assign(globalThis, {
  IS_REACT_ACT_ENVIRONMENT: true,
  __APP_VERSION__: 'test',
  __APP_COMMIT__: 'test',
  __APP_BUILD_IDENTITY__: 'test',
  __APP_BUILD_AT__: '2026-12-18T00:00:00.000Z',
})

const STORAGE_KEY = 'kition.desktop.state.v1'
const REPOSITORY = 'https://github.com/KitionAI/kition'

let container: HTMLDivElement
let root: Root | null = null
let loaded: Loaded

async function flush() {
  for (let round = 0; round < 5; round += 1) await act(async () => { await Promise.resolve() })
}

async function mount() {
  container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  await act(async () => root!.render(createElement(loaded.AboutSettings)))
  await flush()
}

function starButton() {
  return container.querySelector<HTMLButtonElement>('[data-testid="about-star-on-github"]')
}

describe('Settings › About: Star on GitHub', () => {
  beforeEach(async () => {
    window.localStorage.clear()
    loaded = await load()
  })

  afterEach(async () => {
    await act(async () => root?.unmount())
    root = null
    container?.remove()
  })

  it('opens the repository in the system browser, answers the star prompt for good, and then says thanks', async () => {
    await mount()
    expect(starButton()?.textContent).toBe('Star on GitHub')
    await act(async () => starButton()?.click())
    await flush()

    expect(vi.mocked(loaded.openExternalURL).mock.calls).toEqual([[REPOSITORY]])
    expect(starButton()?.textContent).toBe('Thanks ★')
    expect((await loaded.state.loadDesktopState()).starPrompt.completed).toBe(true)
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')).toMatchObject({ starPrompt: { completed: true } })
  })

  it('answers nothing when the page did not open', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    vi.mocked(loaded.openExternalURL).mockResolvedValueOnce(false)
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...loaded.state.emptyDesktopState(), revision: 1 }))
    await mount()
    await act(async () => starButton()?.click())
    await flush()

    expect(starButton()?.textContent).toBe('Star on GitHub')
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')).toMatchObject({ starPrompt: { completed: false }, revision: 1 })
    expect(warn).toHaveBeenCalledWith('[star-prompt] the page did not open')
    warn.mockRestore()
  })
})
