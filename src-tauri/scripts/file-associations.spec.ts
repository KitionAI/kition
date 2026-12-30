import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { desktopFileAssociations } from './file-associations.mjs'

let configDir: string
let kitsDir: string

beforeEach(() => {
  configDir = fs.mkdtempSync(path.join(os.tmpdir(), 'kition-associations-'))
  kitsDir = path.join(configDir, 'kits')
  for (const file of fs.readdirSync('crates/kition-kits/tests/fixtures/kits')) {
    const folder = path.join(kitsDir, path.basename(file, '.json') + '-ui')
    fs.mkdirSync(folder, { recursive: true })
    fs.copyFileSync(path.join('crates/kition-kits/tests/fixtures/kits', file), path.join(folder, 'kit.json'))
  }
})
afterEach(() => fs.rmSync(configDir, { recursive: true, force: true }))

describe('Open With', () => {
  it('declares editor, viewer and native types in the macOS bundle without claiming defaults', () => {
    const { fileAssociations } = desktopFileAssociations({ os: 'macos', kitsDir, configDir })
    const extensions = fileAssociations.flatMap((entry) => entry.ext)
    expect(new Set(extensions).size).toBe(extensions.length)
    for (const ext of ['docx', 'xlsx', 'pptx', 'pdf', 'md', 'html', 'svg', 'kboard']) {
      expect(fileAssociations.find((entry) => entry.ext.includes(ext))).toMatchObject({ role: 'Editor', rank: 'Alternate' })
    }
    for (const ext of ['xls', 'png', 'json', 'txt', 'mp4', 'mp3']) {
      expect(fileAssociations.find((entry) => entry.ext.includes(ext))).toMatchObject({ role: 'Viewer', rank: 'Alternate' })
    }
    const native = fileAssociations.find((entry) => entry.ext.includes('kboard'))
    expect(native.exportedType.identifier).toMatch(/^com\.kition\./)
    expect(native.contentTypes).toEqual([native.exportedType.identifier])
    for (const ext of ['doc', 'ppt', 'exe', 'zip']) expect(extensions).not.toContain(ext)
  })

  it('registers the same extensions as choices in Explorer and removes only Kition registrations', () => {
    const { fileAssociations } = desktopFileAssociations({ os: 'macos', kitsDir, configDir })
    const bundle = desktopFileAssociations({ os: 'windows', kitsDir, configDir })
    expect(bundle.fileAssociations).toBeUndefined()
    const hooks = fs.readFileSync(bundle.windows.nsis.installerHooks, 'utf8')
    expect(hooks).toContain('!macro NSIS_HOOK_POSTINSTALL')
    expect(hooks).toContain('!macro NSIS_HOOK_POSTUNINSTALL')
    // The kition command goes while Kition's program is still there to do it.
    expect(hooks).toMatch(/!macro NSIS_HOOK_PREUNINSTALL\n[^!]*--kition-remove-command[^!]*!macroend/)
    expect(hooks).toContain('"$INSTDIR\\${MAINBINARYNAME}.exe" "%1"')
    for (const ext of fileAssociations.flatMap((entry) => entry.ext)) {
      const key = '"Software\\Classes\\.' + ext + '\\OpenWithProgids" "Kition.Document"'
      expect(hooks).toContain('WriteRegStr SHCTX ' + key + ' ""')
      expect(hooks).toContain('DeleteRegValue SHCTX ' + key)
    }
    expect(hooks).not.toMatch(/UserChoice|WriteRegStr SHCTX "Software\\Classes\\\.\w+"|DeleteRegKey SHCTX "Software\\Classes\\\./)
  })

  it('only offers installed document formats and refuses unsafe extension names', () => {
    fs.rmSync(kitsDir, { recursive: true })
    const folder = path.join(kitsDir, 'ink-ui')
    fs.mkdirSync(folder, { recursive: true })
    const manifest = (ext: string) => fs.writeFileSync(path.join(folder, 'kit.json'), JSON.stringify({
      id: 'kit.ink', formats: [{ extensions: [ext] }], exports: [{ extension: 'out' }],
    }))
    manifest('.INK')
    const extensions = desktopFileAssociations({ os: 'macos', kitsDir, configDir }).fileAssociations.flatMap((entry) => entry.ext)
    expect(extensions).toContain('ink')
    for (const ext of ['out', 'kboard', 'xlsx']) expect(extensions).not.toContain(ext)
    manifest('bad"\n!include')
    expect(() => desktopFileAssociations({ os: 'windows', kitsDir, configDir })).toThrow(/extension/)
  })
})

describe('A folder only an administrator may change', () => {
  it('is looked at before the uninstaller changes anything, and Setup brings what looks at it', () => {
    const bundle = desktopFileAssociations({ os: 'windows', kitsDir, configDir })
    const hooks = fs.readFileSync(bundle.windows.nsis.installerHooks, 'utf8')
    // Above all before the kition command goes.
    expect(hooks).toContain('!macro NSIS_HOOK_PREUNINSTALL\n  Call un.KitionBeforeUninstall\n')
    // The packager runs in a folder of its own.
    const included = hooks.match(/^!include "(.+)"$/m)?.[1] ?? ''
    expect(path.isAbsolute(included)).toBe(true)
    const looks = fs.readFileSync(included, 'utf8')
    for (const name of ['Section "-Kition folder"', 'Function un.KitionBeforeUninstall']) expect(looks).toContain(name)
  })
})
