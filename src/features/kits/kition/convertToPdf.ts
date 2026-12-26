import { kitCatalog, type KitCatalogEntry } from '@/lib/kitCatalog'
import { KitEngine, shareResources } from '@kition/sdk/editor/engine'
import { resolveKitResourcesURL } from '@/services/workspaceFiles'
import { KITION_KIT_HOST } from './kitionHost'

/**
 * "Create PDF from a file" (Kition Desktop host action `convert.toPdf`, docs/kits.md): another
 * kit of this build opens the file in its own engine, in a worker of Kition's page, and exports
 * it to PDF as its manifest says (`agent.export` with `pdf` among its `exports`, the same
 * convention the agent's export tool uses): a Word file through the kit that edits Word files, a
 * workbook through the spreadsheet kit, a deck through the presentation kit. Kition names no kit:
 * whichever kits of this build declare it convert, and nothing else does.
 */
export type PdfConverter = { kit: KitCatalogEntry; extensions: readonly string[] }

/** The kits that make PDFs of their files, and the extensions each opens; never the kit `except`. */
export function pdfConverters(except?: string): PdfConverter[] {
  return kitCatalog()
    .filter((kit) => kit.id !== except && kit.exportBytes?.formats.includes('pdf'))
    .map((kit) => ({ kit, extensions: [...kit.edits, ...kit.views].filter((extension) => extension !== 'pdf') }))
    .filter((converter) => converter.extensions.length > 0)
}

const extensionOf = (name: string) => /\.([^./]+)$/.exec(name)?.[1]?.toLowerCase() ?? ''

function decodeBase64(text: string) {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes
}

/** The PDF name of `name`: its extension replaced. */
export function pdfName(name: string) {
  const last = name.split('/').pop() ?? name
  const dot = last.lastIndexOf('.')
  return `${dot > 0 ? last.slice(0, dot) : last}.pdf`
}

/**
 * The PDF of the workspace file `path` (`bytes` its content), made by the kit that converts its
 * extension; throws when none does or its engine fails. `except` is the asking kit.
 */
export async function convertToPdf(path: string, bytes: ArrayBuffer, except?: string): Promise<Uint8Array> {
  const extension = extensionOf(path)
  const converter = pdfConverters(except).find((each) => each.extensions.includes(extension))
  const exporting = converter?.kit.exportBytes
  if (!converter || !exporting) throw new Error(`no kit of this Kition makes PDFs of .${extension || '(none)'} files`)
  const name = path.split('/').pop() ?? path
  shareResources(resolveKitResourcesURL())
  const { lend, fonts } = KITION_KIT_HOST
  // Opened as its editor opens it: the files beside it, and the computer's fonts it names.
  const engine = await KitEngine.open(converter.kit.engine, name, bytes, lend?.(path) ?? null, null, false, false, fonts ?? null)
  try {
    const answer = JSON.parse(await engine.execute(exporting.command, { ...exporting.params, format: 'pdf' })) as Record<string, unknown>
    const data = answer[exporting.data]
    if (typeof data !== 'string') throw new Error(`${converter.kit.title} answered no PDF`)
    const pdf = decodeBase64(data)
    if (String.fromCharCode(...pdf.subarray(0, 5)) !== '%PDF-') throw new Error(`${converter.kit.title} answered no PDF`)
    return pdf
  } finally {
    engine.dispose()
  }
}
