import i18next from 'i18next'
import { getDesktopBridge, uint8ArrayToBase64, type DesktopPrintJob } from '@/services/desktop'
import { KitRpcError } from '@kition/sdk/protocol'
import { convertToPdf, pdfConverters, pdfName } from './convertToPdf'
import { readKitFile } from './kitionHost'
import { setBeforeCloseHook } from './kitCloseHooks'

/**
 * Kition Desktop's own host actions for kits (Kit UI protocol section 7j, `host/action` with an id
 * of the host's, each listed as the capability `action:<id>`): what a web editor cannot do itself
 * and the desktop can, defined in docs/kits.md ("Kition Desktop host actions"). A kit offers the
 * control for one only when the host lists it, and sends it from a person's gesture. Every answer
 * carries `done`, and the action's own fields beside it.
 */
export type KitHostAction = (params: Record<string, unknown>) => Promise<{ done: boolean; message?: string } & Record<string, unknown>>

/** A refusal of `host/action`, with its reason (`not-allowed`, `no-gesture`, `not-found`, `failed`). */
function refuse(reason: 'not-allowed' | 'no-gesture' | 'not-found' | 'failed', message: string): never {
  throw new KitRpcError(-32000, message, { reason })
}

/**
 * Whether the person just made a gesture: the page's transient user activation, which a click or a
 * key in the kit's frame gives Kition's page too. Where the platform does not say, it counts.
 */
function gesture() {
  const activation = (globalThis.navigator as Navigator & { userActivation?: { isActive: boolean } } | undefined)?.userActivation
  return activation ? activation.isActive : true
}

function needsGesture(id: string) {
  if (!gesture()) refuse('no-gesture', `${id} needs a person's gesture in the kit`)
}

const text = (value: unknown, name: string, limit = 500) => {
  if (typeof value !== 'string' || !value || value.length > limit || /[\u0000-\u001f]/.test(value)) refuse('not-allowed', `${name} is a short text`)
  return value
}
const optionalText = (value: unknown, name: string) => (value === undefined || value === null ? undefined : text(value, name, 128))

/** The settings of a `print.submit`, checked for shape; the desktop shell checks them against the printer. */
function printJob(params: Record<string, unknown>): DesktopPrintJob {
  const copies = params.copies
  if (copies !== undefined && (!Number.isInteger(copies) || (copies as number) < 1 || (copies as number) > 999)) refuse('not-allowed', 'copies are 1 to 999')
  const duplex = params.duplex
  if (duplex !== undefined && duplex !== 'none' && duplex !== 'long-edge' && duplex !== 'short-edge') refuse('not-allowed', 'duplex is none, long-edge, or short-edge')
  const orientation = params.orientation
  if (orientation !== undefined && orientation !== 'portrait' && orientation !== 'landscape') refuse('not-allowed', 'orientation is portrait or landscape')
  const job: DesktopPrintJob = { printer: text(params.printer, 'printer', 200), title: typeof params.title === 'string' ? params.title.slice(0, 200) : '' }
  if (copies !== undefined) job.copies = copies as number
  if (typeof params.collate === 'boolean') job.collate = params.collate
  if (typeof params.grayscale === 'boolean') job.grayscale = params.grayscale
  const pages = optionalText(params.pages, 'pages')
  if (pages !== undefined) {
    if (!/^\s*\d+(\s*-\s*\d+)?(\s*,\s*\d+(\s*-\s*\d+)?)*\s*$/.test(pages)) refuse('not-allowed', 'pages are numbers and ranges such as 1-3,5')
    job.pages = pages
  }
  const paper = optionalText(params.paper, 'paper')
  if (paper !== undefined) job.paper = paper
  const tray = optionalText(params.tray, 'tray')
  if (tray !== undefined) job.tray = tray
  if (duplex !== undefined) job.duplex = duplex as DesktopPrintJob['duplex']
  if (orientation !== undefined) job.orientation = orientation as DesktopPrintJob['orientation']
  return job
}

/** An `ArrayBuffer` from any realm (the kit's frame is one of its own). */
const isBytes = (value: unknown): value is ArrayBuffer => Object.prototype.toString.call(value) === '[object ArrayBuffer]'

const failure = (error: unknown) => (error instanceof Error ? error.message : String(error)).slice(0, 300)

/**
 * Printing from the kit's own print dialog (`print.printers`, `print.options`, `print.submit`), for
 * a kit whose manifest says `files.print`: the printers, what one offers, and a job of the PDF the
 * kit made with the person's settings. Without the desktop shell there are none, and the kit's
 * dialog falls back to the system's print dialog (`files/print`).
 */
function printActions(): Record<string, KitHostAction> {
  const bridge = getDesktopBridge()
  if (!bridge?.ListPrinters || !bridge.PrinterOptions || !bridge.SubmitPrintJob) return {}
  const { ListPrinters, PrinterOptions, SubmitPrintJob } = bridge
  return {
    'print.printers': async () => {
      needsGesture('print.printers')
      const { printers } = await ListPrinters().catch((error: unknown) => refuse('failed', failure(error)))
      return { done: true, printers }
    },
    'print.options': async (params) => {
      needsGesture('print.options')
      const printer = text(params.printer, 'printer', 200)
      const { options } = await PrinterOptions({ printer }).catch((error: unknown) => refuse('not-found', failure(error)))
      return { done: true, options }
    },
    'print.submit': async (params) => {
      needsGesture('print.submit')
      if (!isBytes(params.bytes) || !params.bytes.byteLength) refuse('not-allowed', 'print.submit takes the PDF as bytes')
      const job = printJob(params)
      const answer = await SubmitPrintJob(new Uint8Array(params.bytes), job).catch((error: unknown) => refuse('failed', failure(error)))
      return { done: true, job: answer.job ?? null }
    },
  }
}

/**
 * `document.beforeClose`: the kit names one of its commands (and its params) for Kition to run
 * before the document closes, as its own change, saving the document (`kitCloseHooks.ts`); `null`
 * withdraws it. A kit sends it whenever the person's preference changes, gesture or not.
 */
function closeActions(path: string): Record<string, KitHostAction> {
  return {
    'document.beforeClose': async (params) => {
      if (params.command === null) {
        setBeforeCloseHook(path, null)
        return { done: true }
      }
      const command = text(params.command, 'command', 100)
      const stepParams = params.params && typeof params.params === 'object' && !Array.isArray(params.params) ? (params.params as Record<string, unknown>) : {}
      try {
        setBeforeCloseHook(path, { command, params: stepParams })
      } catch (error) {
        refuse('not-allowed', failure(error))
      }
      return { done: true }
    },
  }
}

function decodeBase64(text: string) {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes.buffer as ArrayBuffer
}

const HASHES: Record<string, number> = { sha256: 32, sha384: 48, sha512: 64 }

/**
 * Signing with the system's identities (`sign.identities`, `sign.digest`): the macOS keychain and
 * the Windows certificate store, smart cards the system knows included. The kit builds the
 * signature (CMS) itself around the digest it computed; the host signs only that digest, after the
 * person confirmed it in Kition's own dialog, and the private key never leaves the store.
 */
function signActions(): Record<string, KitHostAction> {
  const bridge = getDesktopBridge()
  if (!bridge?.ListSigningIdentities || !bridge.SignDigest) return {}
  const { ListSigningIdentities, SignDigest } = bridge
  return {
    'sign.identities': async () => {
      needsGesture('sign.identities')
      const { identities } = await ListSigningIdentities().catch((error: unknown) => refuse('failed', failure(error)))
      return { done: true, identities: identities.map((each) => ({ id: each.id, name: each.name, certificate: decodeBase64(each.certificate), chain: each.chain.map(decodeBase64) })) }
    },
    'sign.digest': async (params) => {
      needsGesture('sign.digest')
      const identity = text(params.identity, 'identity', 128)
      const hash = typeof params.hash === 'string' && params.hash in HASHES ? params.hash : refuse('not-allowed', 'hash is sha256, sha384, or sha512')
      if (!isBytes(params.digest) || params.digest.byteLength !== HASHES[hash]) refuse('not-allowed', `a ${hash} digest is ${HASHES[hash]} bytes`)
      const purpose = typeof params.purpose === 'string' ? params.purpose.slice(0, 200) : ''
      const signed = await SignDigest({ id: identity, digest: uint8ArrayToBase64(new Uint8Array(params.digest)), hash, purpose }).catch((error: unknown) => refuse('failed', failure(error)))
      if (!signed) return { done: false, message: i18next.t('kitHost.notSigned', { ns: 'workspace' }) }
      return { done: true, signature: decodeBase64(signed.signature), scheme: signed.scheme, encoding: signed.encoding }
    },
  }
}

/** `mail.send`: a new message in the person's mail app with the kit's bytes attached; they send it. */
function mailActions(): Record<string, KitHostAction> {
  const SendMail = getDesktopBridge()?.SendMail
  if (!SendMail) return {}
  return {
    'mail.send': async (params) => {
      needsGesture('mail.send')
      if (!isBytes(params.bytes) || !params.bytes.byteLength) refuse('not-allowed', 'mail.send takes the attachment as bytes')
      const name = text(params.name, 'name', 200)
      const subject = typeof params.subject === 'string' ? params.subject.slice(0, 300) : ''
      const to = Array.isArray(params.to) ? params.to.filter((address): address is string => typeof address === 'string').slice(0, 50) : []
      const { opened } = await SendMail(new Uint8Array(params.bytes), { name, subject, to }).catch((error: unknown) => refuse('failed', failure(error)))
      return { done: opened }
    },
  }
}

/** `policy.preferences`: the administrator's defaults for this kit, and the ones the person may not change. */
function policyActions(kitId: string): Record<string, KitHostAction> {
  const ReadKitPolicy = getDesktopBridge()?.ReadKitPolicy
  if (!ReadKitPolicy) return {}
  return {
    'policy.preferences': async () => {
      const { preferences, locked } = await ReadKitPolicy({ kit: kitId }).catch(() => ({ preferences: {}, locked: [] as string[] }))
      return { done: true, preferences, locked }
    },
  }
}

/** `scan.scanners` and `scan.acquire`: pages from a scanner, as images the kit inserts. */
function scanActions(): Record<string, KitHostAction> {
  const bridge = getDesktopBridge()
  if (!bridge?.ListScanners || !bridge.ScanImages) return {}
  const { ListScanners, ScanImages } = bridge
  return {
    'scan.scanners': async () => {
      needsGesture('scan.scanners')
      const { scanners } = await ListScanners().catch((error: unknown) => refuse('failed', failure(error)))
      return { done: true, scanners }
    },
    'scan.acquire': async (params) => {
      needsGesture('scan.acquire')
      const source = params.source === 'feeder' || params.source === 'flatbed' ? params.source : undefined
      const color = params.color === 'color' || params.color === 'gray' || params.color === 'bw' ? params.color : undefined
      const resolution = Number.isInteger(params.resolution) && (params.resolution as number) >= 50 && (params.resolution as number) <= 1200 ? (params.resolution as number) : undefined
      const scanner = params.scanner === undefined ? undefined : text(params.scanner, 'scanner', 200)
      const { images } = await ScanImages({ ...(scanner ? { scanner } : {}), ...(source ? { source } : {}), ...(color ? { color } : {}), ...(resolution ? { resolution } : {}) }).catch((error: unknown) => refuse('failed', failure(error)))
      return { done: images.length > 0, images: images.map((image) => ({ name: image.name, mime: image.mime, bytes: decodeBase64(image.base64) })) }
    },
  }
}

/**
 * `convert.toPdf`: the person chooses files another kit of this build makes PDFs of (a Word file,
 * a workbook, a deck), and that kit's engine converts each (`convertToPdf.ts`). Answers the PDFs'
 * names and bytes; the kit inserts them or opens them (`files/openDocument`).
 */
function convertActions(kitId: string, pick: KitHostActionContext['pick']): Record<string, KitHostAction> {
  const accept = [...new Set(pdfConverters(kitId).flatMap((converter) => converter.extensions))]
  if (!accept.length) return {}
  return {
    'convert.toPdf': async (params) => {
      needsGesture('convert.toPdf')
      const chosen = await pick({ purpose: i18next.t('kitHost.chooseFilesForPdf', { ns: 'workspace' }), mode: 'open', accept, multiple: params.multiple === true })
      const files: Array<{ name: string; bytes: ArrayBuffer }> = []
      for (const path of chosen) {
        try {
          const { bytes } = await readKitFile(path)
          const pdf = await convertToPdf(path, bytes, kitId)
          files.push({ name: pdfName(path), bytes: pdf.buffer.slice(pdf.byteOffset, pdf.byteOffset + pdf.byteLength) as ArrayBuffer })
        } catch (error) {
          refuse('failed', `${path.split('/').pop()}: ${failure(error)}`)
        }
      }
      return { done: files.length > 0, files }
    },
  }
}

/** What the host actions of one kit frame know about it. */
export type KitHostActionContext = {
  /** The kit's id (`kit.pdf`). */
  kitId: string
  /** The kit's manifest's `files` lists, when it has them. */
  files: { print?: boolean } | null
  /** The workspace file the frame edits. */
  path: string
  /** The frame saves its document: not read-only, and a workspace file (not a document not saved yet). */
  saves: boolean
  /** The frame's workspace picker: answers the workspace paths the person chose. */
  pick: (request: { purpose: string; mode: 'open'; accept: string[]; multiple?: boolean }) => Promise<string[]>
}

/**
 * The host actions Kition Desktop serves the kit frame `context` describes: printing for a kit
 * that may print, a command before its document closes for a frame that saves it, signing, mail,
 * scanning, PDFs made by other kits, and the administrator's defaults.
 */
export function kitionHostActions(context: KitHostActionContext): Record<string, KitHostAction> {
  return {
    ...(context.files?.print ? printActions() : {}),
    ...(context.saves ? closeActions(context.path) : {}),
    ...signActions(),
    ...mailActions(),
    ...scanActions(),
    ...convertActions(context.kitId, context.pick),
    ...policyActions(context.kitId),
  }
}
