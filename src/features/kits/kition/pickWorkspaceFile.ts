import i18next from 'i18next'
import { chooseFilesToImport, getDesktopBridge, importWorkspaceFile, importWorkspaceFileContent } from '@/services/desktop'
import type { KitFilesChosen } from '@/services/desktopClient/bridge'
import type { KitFilesPickParams } from '@kition/sdk/protocol'
import { warnDataLeft, warnLinkedAside } from './kitPackages'

const extensionOf = (name: string) => name.split('.').pop()?.toLowerCase() ?? ''
const folderOf = (path: string) => (path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '')

/**
 * The storage reference of a place outside the workspace the person chose to save to in the
 * system's dialog: the token the desktop shell keeps its path under, and the file's name. It starts
 * with a dot, so no workspace operation ever takes it for a workspace path (`visiblePath`).
 */
const CHOSEN_PREFIX = '.chosen/'

export function chosenPlaceRef(token: string, name: string) {
  return `${CHOSEN_PREFIX}${token}/${name}`
}

/** The token of a chosen place's reference and its file's name, or `null` for any other reference. */
export function chosenPlace(ref: string) {
  if (!ref.startsWith(CHOSEN_PREFIX)) return null
  const [token, name, ...rest] = ref.slice(CHOSEN_PREFIX.length).split('/')
  return token && name && !rest.length ? { token, name } : null
}

/** The token of a chosen place's reference, or `null` for any other reference. */
export const chosenPlaceToken = (ref: string) => chosenPlace(ref)?.token ?? null

/** Writes a file to a place outside the workspace the person chose (once): the desktop shell holds its path. */
export async function writeChosenPlace(token: string, bytes: Uint8Array, keepForReveal = false) {
  const write = getDesktopBridge()?.WriteChosenFile
  if (!write || !(keepForReveal ? await write(token, bytes, true) : await write(token, bytes))) throw new Error('the chosen place could not be written')
}

/** A browser file chooser; answers the chosen files, none when the person cancels. */
function chooseInPage(accept: string[], multiple: boolean) {
  return new Promise<File[]>((resolve) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.multiple = multiple
    input.accept = accept.map((extension) => `.${extension}`).join(',')
    input.addEventListener('change', () => resolve([...(input.files ?? [])]), { once: true })
    input.addEventListener('cancel', () => resolve([]), { once: true })
    input.click()
  })
}

/** Whether this Kition shows the system's own dialogs for every kind of pick (the desktop shell). */
export function hasSystemPicker() {
  return Boolean(getDesktopBridge()?.ChooseKitFiles)
}

/**
 * A kit's pick from this computer (KitFiles 1.2 FA6), in the system's own dialog where there is
 * one: answers storage references. A file inside the workspace is itself; a file outside it is
 * copied into the workspace beside the document first; a place to save outside the workspace is a
 * chosen place the desktop shell writes once (`chosenPlaceRef`). A folder outside the workspace is
 * refused (`refused` counts them), since a kit lists and reads only the workspace's files. Without
 * the desktop shell, only files to open, through the browser's chooser.
 */
export async function pickFromComputer(documentPath: string, request: KitFilesPickParams): Promise<{ refs: string[]; refused: number }> {
  const folder = folderOf(documentPath)
  const accept = request.accept.map((extension) => extension.toLowerCase())
  const wanted = (name: string) => !accept.length || accept.includes(extensionOf(name))
  const bridge = getDesktopBridge()
  if (bridge?.ChooseKitFiles) {
    const answer = await bridge.ChooseKitFiles({
      mode: request.mode,
      accept,
      ...(request.multiple ? { multiple: true } : {}),
      ...(request.suggestedName ? { suggested_name: request.suggestedName } : {}),
      ...(request.purpose ? { title: request.purpose } : {}),
    })
    const refs: string[] = []
    let refused = 0
    for (const chosen of answer.canceled ? [] : answer.chosen) {
      const ref = await chosenRef(chosen, folder, request.mode, wanted)
      if (ref) refs.push(ref)
      else refused += 1
    }
    return { refs, refused }
  }
  if (request.mode !== 'open') return { refs: [], refused: 0 }
  if (bridge?.ChooseFilesToImport) {
    const chosen = await chooseFilesToImport()
    const sources = chosen.canceled ? [] : chosen.paths.filter(wanted).slice(0, request.multiple ? undefined : 1)
    const refs = await Promise.all(sources.map((source) => importOutside(source, folder)))
    return { refs: refs.filter((ref): ref is string => Boolean(ref)), refused: 0 }
  }
  const files = (await chooseInPage(accept, Boolean(request.multiple))).filter((file) => wanted(file.name))
  const refs: string[] = []
  for (const file of files) {
    const imported = await importWorkspaceFileContent({ folder, filename: file.name }, file)
    const ref = importedRef(imported)
    if (ref) refs.push(ref)
  }
  return { refs, refused: 0 }
}

async function importOutside(source: string, folder: string) {
  const filename = source.replace(/\\/g, '/').split('/').pop() ?? source
  const imported = await importWorkspaceFile({ folder, filename, source_path: source })
  return importedRef(imported)
}

/** The path of a file just brought in, once the person is told of files it links that went into a folder beside it, and of what did not come in. */
function importedRef(imported: { imported_path?: string; aside?: string[]; incomplete?: boolean } | null | undefined) {
  if (!imported?.imported_path) return null
  const t = i18next.getFixedT(null, 'workspace')
  warnLinkedAside(imported.imported_path, imported.aside, t)
  if (imported.incomplete) warnDataLeft(imported.imported_path, t)
  return imported.imported_path
}

async function chosenRef(chosen: KitFilesChosen, folder: string, mode: KitFilesPickParams['mode'], wanted: (name: string) => boolean) {
  if ('workspace' in chosen) return mode === 'folder' || wanted(chosen.workspace) ? chosen.workspace : null
  if ('outside' in chosen) return wanted(chosen.outside) ? importOutside(chosen.outside, folder) : null
  if ('token' in chosen) return wanted(chosen.name) ? chosenPlaceRef(chosen.token, chosen.name) : null
  return null
}

/**
 * A kit's `host/pick` (Kit UI protocol): the person chooses one file, and Kition copies it into the
 * workspace next to the document, so the kit reads it like any workspace file. Answers its
 * workspace path, or null when the person cancels.
 */
export async function pickWorkspaceFile(documentPath: string, accept: string[]) {
  const { refs } = await pickFromComputer(documentPath, { purpose: i18next.t('kitHost.chooseFile', { ns: 'workspace' }), mode: 'open', accept })
  return refs[0] ?? null
}
