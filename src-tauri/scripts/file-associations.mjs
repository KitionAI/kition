// The same extensions for Finder and Explorer, from the packages actually bundled with the app.
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { HOST_FORMATS } from '../../src/services/hostFormats.ts'
import { PLACE_COMMAND_HOOK, REMOVE_COMMAND_HOOK } from './bundled-command.mjs'

// These formats have a preview without a kit. Office files require a reader for the exact
// extension, even when the workspace tree gives them the same label as a newer format.
const previews = new Set(['markdown', 'pdf', 'csv', 'json', 'text', 'html', 'image', 'video', 'audio'])

function documentTypes(kitsDir) {
  const types = new Map()
  for (const { format, extensions } of HOST_FORMATS) {
    if (previews.has(format)) {
      for (const extension of extensions) types.set(extension, { role: 'Viewer' })
    }
  }
  const folders = fs.existsSync(kitsDir) ? fs.readdirSync(kitsDir).sort() : []
  for (const folder of folders) {
    const file = path.join(kitsDir, folder, 'kit.json')
    if (!folder.endsWith('-ui') || !fs.existsSync(file)) continue
    const manifest = JSON.parse(fs.readFileSync(file, 'utf8'))
    for (const { extensions, role = 'edit', mime } of manifest.formats) {
      if (role !== 'edit' && role !== 'view') continue
      for (const raw of extensions) {
        const extension = raw.replace(/^\./, '').toLowerCase()
        // These strings also go into the installer source.
        if (!/^[a-z0-9]+$/.test(extension)) throw new Error(`Invalid file extension in ${file}`)
        if (types.get(extension)?.role === 'Editor') continue
        types.set(extension, { role: role === 'edit' ? 'Editor' : 'Viewer', mime })
      }
    }
  }
  return types
}

const officeContentTypes = {
  docx: 'org.openxmlformats.wordprocessingml.document',
  xlsx: 'org.openxmlformats.spreadsheetml.sheet',
  pptx: 'org.openxmlformats.presentationml.presentation',
}

function macAssociation([extension, { role, mime }]) {
  const association = { ext: [extension], role, rank: 'Alternate' }
  if (mime?.startsWith('application/vnd.kition.')) {
    const identifier = `com.kition.${extension}`
    association.contentTypes = [identifier]
    association.exportedType = { identifier, conformsTo: ['public.data', 'public.content'] }
    association.mimeType = mime
  } else if (Object.hasOwn(officeContentTypes, extension)) {
    association.contentTypes = [officeContentTypes[extension]]
  }
  return association
}

/** What Setup and the uninstaller do in a folder only an administrator may change. */
const FOLDER_RIGHTS = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'windows', 'folder-rights.nsh')

// Tauri's NSIS fileAssociations macro writes the default file class. OpenWithProgids only
// adds Kition to the list, leaving the person's choice and every other handler untouched. The
// installer takes one file of hooks: the kition command's is here too, and that of Kition's folder.
function installerHooks(extensions) {
  const keys = extensions.map((ext) => `"Software\\Classes\\.${ext}\\OpenWithProgids" "Kition.Document"`)
  const changed = "  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'"
  return [
    `!include "${FOLDER_RIGHTS}"`,
    '!macro NSIS_HOOK_POSTINSTALL',
    '  WriteRegStr SHCTX "Software\\Classes\\Kition.Document" "" "Kition Document"',
    '  WriteRegStr SHCTX "Software\\Classes\\Kition.Document\\Application" "ApplicationName" "Kition"',
    '  WriteRegStr SHCTX "Software\\Classes\\Kition.Document\\shell\\open\\command" "" \'"$INSTDIR\\${MAINBINARYNAME}.exe" "%1"\'',
    ...keys.map((key) => `  WriteRegStr SHCTX ${key} ""`),
    changed,
    ...PLACE_COMMAND_HOOK,
    '!macroend',
    '!macro NSIS_HOOK_PREUNINSTALL',
    '  Call un.KitionBeforeUninstall',
    ...REMOVE_COMMAND_HOOK,
    '!macroend',
    '!macro NSIS_HOOK_POSTUNINSTALL',
    ...keys.map((key) => `  DeleteRegValue SHCTX ${key}`),
    '  DeleteRegKey SHCTX "Software\\Classes\\Kition.Document"',
    changed,
    '!macroend',
    '',
  ].join('\n')
}

export function desktopFileAssociations({ os, kitsDir, configDir }) {
  if (os === 'macos') return { fileAssociations: [...documentTypes(kitsDir)].map(macAssociation) }
  if (os === 'windows') {
    const hooks = path.join(configDir, 'open-with.nsh')
    fs.writeFileSync(hooks, installerHooks([...documentTypes(kitsDir).keys()]))
    return { windows: { nsis: { installerHooks: hooks } } }
  }
  return {}
}
