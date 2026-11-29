import { afterEach, describe, expect, it, vi } from 'vitest'

const files = vi.hoisted(() => ({ read: new Map<string, string>() }))
vi.mock('./kitionHost', async (original) => ({
  ...(await original<typeof import('./kitionHost')>()),
  readKitFile: async (path: string) => ({ bytes: new TextEncoder().encode(files.read.get(path) ?? '').buffer, stamp: null }),
}))
const converted = vi.hoisted(() => ({ calls: [] as string[] }))
vi.mock('./convertToPdf', async (original) => ({
  ...(await original<typeof import('./convertToPdf')>()),
  convertToPdf: async (path: string) => {
    converted.calls.push(path)
    if (path.endsWith('broken.docx')) throw new Error('the engine stopped')
    return new TextEncoder().encode('%PDF-1.7 converted')
  },
}))

import { hasBeforeCloseHook } from './kitCloseHooks'
import { kitionHostActions, type KitHostActionContext } from './kitHostActions'

const reason = (error: unknown) => (error as { data?: { reason?: string } }).data?.reason
const refusal = (run: Promise<unknown>) => run.then(() => 'answered', (error: unknown) => reason(error))
const bytesOf = (text: string) => new TextEncoder().encode(text).buffer as ArrayBuffer
const base64 = (text: string) => btoa(text)

function context(overrides: Partial<KitHostActionContext> = {}): KitHostActionContext {
  return { kitId: 'kit.pdf', files: null, path: 'a.pdf', saves: false, pick: async () => [], ...overrides }
}

const actionIds = (actions: Record<string, unknown>, prefix: string) => Object.keys(actions).filter((id) => id.startsWith(prefix))

afterEach(() => {
  delete window.kitionDesktop
  Reflect.deleteProperty(navigator, 'userActivation')
  converted.calls.length = 0
})

function printingDesktop() {
  const desktop = {
    ListPrinters: vi.fn(async () => ({ printers: [{ id: 'Office_Laser', name: 'Office Laser', default: true }] })),
    PrinterOptions: vi.fn(async () => ({ options: { papers: [{ id: 'A4', name: 'A4' }], trays: [], duplex: ['none', 'long-edge'], color: true, defaults: { paper: 'A4', tray: null, duplex: 'none', grayscale: false } } })),
    SubmitPrintJob: vi.fn(async () => ({ job: 'Office_Laser-7' })),
  }
  window.kitionDesktop = desktop as never
  return desktop
}

describe("Kition Desktop's printing for a kit's own print dialog", () => {
  it('is offered only to a kit that may print, and only by the desktop shell', () => {
    expect(actionIds(kitionHostActions(context({ files: { print: true } })), 'print.')).toEqual([])
    printingDesktop()
    expect(actionIds(kitionHostActions(context()), 'print.')).toEqual([])
    expect(actionIds(kitionHostActions(context({ files: { print: false } })), 'print.')).toEqual([])
    expect(actionIds(kitionHostActions(context({ files: { print: true } })), 'print.')).toEqual(['print.printers', 'print.options', 'print.submit'])
  })

  it("lists printers, reads one's options, and submits a job of the kit's PDF with the settings the person chose", async () => {
    const desktop = printingDesktop()
    const actions = kitionHostActions(context({ files: { print: true } }))
    expect(await actions['print.printers']!({})).toEqual({ done: true, printers: [{ id: 'Office_Laser', name: 'Office Laser', default: true }] })
    expect(await actions['print.options']!({ printer: 'Office_Laser' })).toMatchObject({ done: true, options: { duplex: ['none', 'long-edge'] } })
    const bytes = bytesOf('%PDF-1.7')
    const answer = await actions['print.submit']!({ bytes, printer: 'Office_Laser', title: 'Q3', copies: 2, collate: true, pages: '1-3,5', paper: 'A4', duplex: 'long-edge', grayscale: true, orientation: 'landscape', extra: 'ignored' })
    expect(answer).toEqual({ done: true, job: 'Office_Laser-7' })
    expect(desktop.SubmitPrintJob).toHaveBeenCalledWith(new Uint8Array(bytes), { printer: 'Office_Laser', title: 'Q3', copies: 2, collate: true, grayscale: true, pages: '1-3,5', paper: 'A4', duplex: 'long-edge', orientation: 'landscape' })
  })

  it('refuses malformed jobs and requests without a gesture, and says why the system failed', async () => {
    const desktop = printingDesktop()
    const actions = kitionHostActions(context({ files: { print: true } }))
    const bytes = bytesOf('%PDF')
    for (const wrong of [{ printer: 'P' }, { bytes, printer: '' }, { bytes, printer: 'P', copies: 0 }, { bytes, printer: 'P', pages: '1;rm' }, { bytes, printer: 'P', duplex: 'both' }, { bytes, printer: 'P', paper: 'A4\n' }]) {
      expect(await refusal(actions['print.submit']!(wrong))).toBe('not-allowed')
    }
    expect(desktop.SubmitPrintJob).not.toHaveBeenCalled()
    desktop.SubmitPrintJob.mockRejectedValueOnce(new Error('the printer has no tray "Tray9"'))
    const failed = await actions['print.submit']!({ bytes, printer: 'P', tray: 'Tray9' }).catch((error: unknown) => error)
    expect([reason(failed), (failed as Error).message]).toEqual(['failed', 'the printer has no tray "Tray9"'])
    Object.defineProperty(navigator, 'userActivation', { value: { isActive: false }, configurable: true })
    expect(await refusal(actions['print.printers']!({}))).toBe('no-gesture')
  })
})

describe('a command before the document closes (document.beforeClose)', () => {
  it('is offered to a frame that saves its document, and registers or withdraws the command', async () => {
    expect(actionIds(kitionHostActions(context()), 'document.')).toEqual([])
    const actions = kitionHostActions(context({ path: 'talks/a.pdf', saves: true }))
    expect(actionIds(actions, 'document.')).toEqual(['document.beforeClose'])
    expect(await actions['document.beforeClose']!({ command: 'protect.removeHidden', params: { onClose: true } })).toEqual({ done: true })
    expect(hasBeforeCloseHook('talks/a.pdf')).toBe(true)
    expect(await refusal(actions['document.beforeClose']!({ command: 'rm -rf' }))).toBe('not-allowed')
    expect(await actions['document.beforeClose']!({ command: null })).toEqual({ done: true })
    expect(hasBeforeCloseHook('talks/a.pdf')).toBe(false)
  })
})

describe('signing with the system identities (sign.identities, sign.digest)', () => {
  it('lists identities with their certificates as bytes, and signs only a digest of the right length, once the person confirmed', async () => {
    const SignDigest = vi.fn(async () => ({ signature: base64('sig'), scheme: 'ecdsa' as const, encoding: 'der' as const }))
    window.kitionDesktop = { ListSigningIdentities: async () => ({ identities: [{ id: 'abc', name: 'Alice Example', certificate: base64('cert'), chain: [base64('ca')] }] }), SignDigest } as never
    const actions = kitionHostActions(context())
    const { identities } = (await actions['sign.identities']!({})) as unknown as { identities: Array<{ id: string; certificate: ArrayBuffer; chain: ArrayBuffer[] }> }
    expect(identities[0]!.id).toBe('abc')
    expect(new TextDecoder().decode(identities[0]!.certificate)).toBe('cert')
    expect(new TextDecoder().decode(identities[0]!.chain[0]!)).toBe('ca')
    const digest = new Uint8Array(32).fill(7).buffer
    const signed = (await actions['sign.digest']!({ identity: 'abc', digest, hash: 'sha256', purpose: 'Sign the contract' })) as unknown as { done: boolean; signature: ArrayBuffer; scheme: string }
    expect([signed.done, new TextDecoder().decode(signed.signature), signed.scheme]).toEqual([true, 'sig', 'ecdsa'])
    expect(SignDigest).toHaveBeenCalledWith({ id: 'abc', digest: btoa(String.fromCharCode(...new Uint8Array(32).fill(7))), hash: 'sha256', purpose: 'Sign the contract' })
    expect(await refusal(actions['sign.digest']!({ identity: 'abc', digest: new ArrayBuffer(20), hash: 'sha256' }))).toBe('not-allowed')
    expect(await refusal(actions['sign.digest']!({ identity: 'abc', digest, hash: 'md5' }))).toBe('not-allowed')
    SignDigest.mockResolvedValueOnce(null as never)
    expect(await actions['sign.digest']!({ identity: 'abc', digest, hash: 'sha256' })).toMatchObject({ done: false })
  })
})

describe('mail, scanning, and the administrator', () => {
  it('mail.send attaches the bytes to a new message in the mail app', async () => {
    const SendMail = vi.fn(async () => ({ opened: true }))
    window.kitionDesktop = { SendMail } as never
    const actions = kitionHostActions(context())
    expect(await actions['mail.send']!({ bytes: bytesOf('%PDF'), name: 'Q3.pdf', subject: 'Q3', to: ['alice@example.com', 4] })).toEqual({ done: true })
    expect(SendMail).toHaveBeenCalledWith(new Uint8Array(bytesOf('%PDF')), { name: 'Q3.pdf', subject: 'Q3', to: ['alice@example.com'] })
    expect(await refusal(actions['mail.send']!({ name: 'Q3.pdf' }))).toBe('not-allowed')
  })

  it('scan.acquire answers the pages as images', async () => {
    const ScanImages = vi.fn(async () => ({ images: [{ name: 'Scan 1.png', mime: 'image/png', base64: base64('png') }] }))
    window.kitionDesktop = { ListScanners: async () => ({ scanners: [{ id: 's1', name: 'Office Scanner', sources: ['flatbed', 'feeder'] }] }), ScanImages } as never
    const actions = kitionHostActions(context())
    expect(await actions['scan.scanners']!({})).toEqual({ done: true, scanners: [{ id: 's1', name: 'Office Scanner', sources: ['flatbed', 'feeder'] }] })
    const scanned = (await actions['scan.acquire']!({ scanner: 's1', source: 'feeder', color: 'gray', resolution: 300, other: 1 })) as unknown as { done: boolean; images: Array<{ name: string; bytes: ArrayBuffer }> }
    expect([scanned.done, scanned.images[0]!.name, new TextDecoder().decode(scanned.images[0]!.bytes)]).toEqual([true, 'Scan 1.png', 'png'])
    expect(ScanImages).toHaveBeenCalledWith({ scanner: 's1', source: 'feeder', color: 'gray', resolution: 300 })
  })

  it("policy.preferences answers this kit's defaults, and none when the policy cannot be read", async () => {
    const ReadKitPolicy = vi.fn(async () => ({ preferences: { 'protect.removeHiddenOnClose': true }, locked: ['protect.removeHiddenOnClose'] }))
    window.kitionDesktop = { ReadKitPolicy } as never
    const actions = kitionHostActions(context({ kitId: 'kit.pdf' }))
    expect(await actions['policy.preferences']!({})).toEqual({ done: true, preferences: { 'protect.removeHiddenOnClose': true }, locked: ['protect.removeHiddenOnClose'] })
    expect(ReadKitPolicy).toHaveBeenCalledWith({ kit: 'kit.pdf' })
    ReadKitPolicy.mockRejectedValueOnce(new Error('no file'))
    expect(await actions['policy.preferences']!({})).toEqual({ done: true, preferences: {}, locked: [] })
  })
})

describe('PDFs made by other kits (convert.toPdf)', () => {
  it('asks the picker for files another kit converts, and answers each PDF', async () => {
    files.read.set('in/Report.docx', 'docx bytes')
    const pick = vi.fn(async () => ['in/Report.docx'])
    const actions = kitionHostActions(context({ pick }))
    const answer = (await actions['convert.toPdf']!({ multiple: true })) as unknown as { done: boolean; files: Array<{ name: string; bytes: ArrayBuffer }> }
    expect(pick).toHaveBeenCalledWith(expect.objectContaining({ mode: 'open', multiple: true, accept: expect.arrayContaining(['docx']) }))
    expect((pick.mock.calls[0] as unknown as [{ accept: string[] }])[0].accept).not.toContain('pdf')
    expect([answer.done, answer.files[0]!.name, new TextDecoder().decode(answer.files[0]!.bytes)]).toEqual([true, 'Report.pdf', '%PDF-1.7 converted'])
    pick.mockResolvedValueOnce([])
    expect(await actions['convert.toPdf']!({})).toEqual({ done: false, files: [] })
    pick.mockResolvedValueOnce(['in/broken.docx'])
    expect(await refusal(actions['convert.toPdf']!({}))).toBe('failed')
  })
})
