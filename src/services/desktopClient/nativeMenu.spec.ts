import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import i18next from 'i18next'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { SUPPORTED_LOCALES, SUPPORTED_NAMESPACES } from '@/i18n/types'
import { NATIVE_MENU_ROWS, nativeMenuLabels, setNativeMenuChecklist } from './nativeMenu'
import { nameNativeMenu } from './runtime'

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

afterEach(() => {
  setNativeMenuChecklist(null)
  delete (window as { kitionDesktop?: unknown }).kitionDesktop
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

  it('in English, names the rows as the menu is built', async () => {
    const menu = readFileSync(resolve(process.cwd(), 'src-tauri/src/menu.rs'), 'utf8')
    const labels = nativeMenuLabels(await translator('en-US'))
    for (const [row, label] of Object.entries(labels)) {
      expect(menu, `menu.rs has no row ${row}`).toContain(`"${row}"`)
      expect(menu, `menu.rs names ${row} otherwise`).toContain(`"${label}"`)
    }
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
