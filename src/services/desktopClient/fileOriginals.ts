/**
 * A person's file as it was before Kition wrote over it: the desktop shell keeps it when a save first replaces a file
 * another program made (document-data standard D20), and writes a copy of it beside the file. Without the desktop app
 * there are no such files.
 */
import { type FileOriginal, type FileOriginalsOf, getDesktopBridge } from './bridge'

export type { FileOriginal, FileOriginalsOf } from './bridge'

/** Whether this Kition keeps files as they were (the desktop app). */
export function servesFileOriginals(): boolean {
  const bridge = getDesktopBridge()
  return Boolean(bridge?.ListFileOriginals && bridge.CopyFileOriginal)
}

/** What is kept of the file, the first one first. */
export async function listFileOriginals(of: FileOriginalsOf): Promise<FileOriginal[]> {
  return (await getDesktopBridge()?.ListFileOriginals?.(of))?.originals ?? []
}

/** Writes the original `sha256` as a new file beside the one it is of; answers its name and the token `RevealChosenFile` shows it by. */
export async function copyFileOriginal(of: FileOriginalsOf, sha256: string): Promise<{ name: string; reveal: string }> {
  const copy = getDesktopBridge()?.CopyFileOriginal
  if (!copy) throw new Error('files as they were are kept by the desktop app')
  return copy({ ...of, sha256 })
}
