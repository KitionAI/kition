import i18next from 'i18next'
import { invoke } from '@tauri-apps/api/core'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { i18nReady, setCurrentLocale } from '@/i18n'
import { SUPPORTED_LOCALES, SUPPORTED_NAMESPACES } from '@/i18n/types'
import { NATIVE_MENU_ROWS, nativeMenuLabels, setNativeMenuChecklist } from './nativeMenu'
import { nameNativeMenu } from './runtime'
import { installTauriBridge } from './tauriBridge'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(undefined) }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ onCloseRequested: vi.fn().mockResolvedValue(() => undefined) }) }))

const localeFiles = import.meta.glob<Record<string, unknown>>('../../i18n/locales/*/*.json', { eager: true, import: 'default' })

/** An i18next of its own with all six locales loaded, as the window has the one it shows. */
async function translator(locale: string) {
  const instance = i18next.createInstance()
  const resources: Record<string, Record<string, Record<string, unknown>>> = {}
  for (const [path, json] of Object.entries(localeFiles)) {
    const [, language, namespace] = /locales\/([^/]+)\/([^/]+)\.json$/.exec(path) ?? []
    if (!(SUPPORTED_NAMESPACES as readonly string[]).includes(namespace)) continue
    resources[language] = { ...resources[language], [namespace]: json }
  }
  await instance.init({ resources, lng: locale, fallbackLng: false, ns: [...SUPPORTED_NAMESPACES], defaultNS: 'common', interpolation: { escapeValue: false } })
  return (key: string, options?: Record<string, unknown>) => instance.t(key, options) as string
}

afterEach(async () => {
  setNativeMenuChecklist(null)
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
  delete window.__KITION_DESKTOP__
  await setCurrentLocale('en-US')
  window.localStorage.clear()
})

describe('the native menu bar', () => {
  it('names every row in each of the six languages', async () => {
    for (const locale of SUPPORTED_LOCALES) {
      const translate = await translator(locale)
      const labels = nativeMenuLabels(translate)
      for (const [row, key] of Object.entries(NATIVE_MENU_ROWS)) {
        const label = labels[row as keyof typeof labels]
        expect(label, `${locale} ${row}`).toBeTruthy()
        expect(label, `${locale} ${row} (${key}) is missing`).not.toBe(key.split(':')[1])
      }
    }
  })

  it('names the rows in the language the window shows', async () => {
    const labels = nativeMenuLabels(await translator('zh-CN'))
    expect(labels.edit).toBe('编辑')
    expect(labels['edit.selectAll']).toBe('全选')
    expect(labels['settings.open']).toBe('设置…')
    expect(labels['community:github']).toBe('在 GitHub 上点 Star')
    expect(nativeMenuLabels(await translator('fr-FR'))['file.saveAs']).toBe('Enregistrer sous…')
  })

  it('names the menu once the window starts, and again in the new language with the progress kept', async () => {
    window.__KITION_DESKTOP__ = { shell: 'tauri', backendOrigin: 'http://127.0.0.1:18101', platform: 'darwin' }
    installTauriBridge()
    await i18nReady
    const named = () => vi.mocked(invoke).mock.calls
      .filter(([command]) => command === 'set_menu_labels')
      .map(([, args]) => (args as { labels: Record<string, string> }).labels)
    await vi.waitFor(() => expect(named()).toHaveLength(1))
    expect(named()[0]).toEqual(nativeMenuLabels(await translator('en-US'), null))

    await nameNativeMenu({ done: 2, total: 6 })
    expect(named().at(-1)?.['help.gettingStarted']).toBe('Getting Started (2 of 6)')

    const before = named().length
    await setCurrentLocale('fr-FR')
    await vi.waitFor(() => expect(named().length).toBeGreaterThan(before))
    const french = nativeMenuLabels(await translator('fr-FR'), { done: 2, total: 6 })
    expect(named().at(-1)).toEqual(french)
    expect(french['help.gettingStarted']).not.toBe(nativeMenuLabels(await translator('fr-FR'), null)['help.gettingStarted'])
    expect(french['file.saveAs']).toBe('Enregistrer sous…')
  })

  it("shows the checklist's progress on Getting Started until it is done", async () => {
    const translate = await translator('en-US')
    expect(nativeMenuLabels(translate, { done: 2, total: 6 })['help.gettingStarted']).toBe('Getting Started (2 of 6)')
    expect(nativeMenuLabels(translate, { done: 6, total: 6 })['help.gettingStarted']).toBe('Getting Started')
    expect(nativeMenuLabels(translate, null)['help.gettingStarted']).toBe('Getting Started')
  })

  it('sends every row with the progress it was last given, and nothing outside the desktop app', async () => {
    await expect(nameNativeMenu({ done: 1, total: 6 })).resolves.toBeUndefined()
    const SetMenuLabels = vi.fn(async () => undefined)
    window.kitionDesktop = { SetMenuLabels } as never
    await nameNativeMenu({ done: 3, total: 6 })
    const labels = (SetMenuLabels.mock.calls.at(-1) as unknown[] | undefined)?.[0] as Record<string, string>
    expect(Object.keys(labels).sort()).toEqual(Object.keys(NATIVE_MENU_ROWS).sort())
    expect(labels).toMatchObject({ 'help.gettingStarted': 'Getting Started (3 of 6)', edit: 'Edit', quit: 'Quit Kition Desktop' })
  })
})
