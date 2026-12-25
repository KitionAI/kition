import { afterEach, describe, expect, it, vi } from 'vitest'

const engine = vi.hoisted(() => ({ opened: [] as Array<{ kit: string; name: string }>, shared: [] as string[], executed: [] as Array<{ command: string; params: unknown }>, answer: '' }))
vi.mock('@kition/sdk/editor/engine', () => ({
  shareResources: (url: string) => engine.shared.push(url),
  KitEngine: {
    open: async (manifest: { kitId: string }, name: string) => {
      engine.opened.push({ kit: manifest.kitId, name })
      return {
        execute: async (command: string, params: unknown) => {
          engine.executed.push({ command, params })
          return engine.answer
        },
        dispose: () => undefined,
      }
    },
  },
}))

import { convertToPdf, pdfConverters, pdfName } from './convertToPdf'

afterEach(() => {
  engine.opened.length = 0
  engine.executed.length = 0
})

describe('PDFs made by the kits of this build', () => {
  it('converts with the kits whose manifests export PDF, never the asking kit and never PDF itself', () => {
    const converters = pdfConverters('kit.pdf')
    const byKit = Object.fromEntries(converters.map((converter) => [converter.kit.id, converter.extensions]))
    expect(byKit['kit.doc']).toContain('docx')
    expect(byKit['kit.sheet']).toContain('xlsx')
    expect(byKit['kit.slide']).toContain('pptx')
    expect(byKit['kit.pdf']).toBeUndefined()
    expect(converters.flatMap((converter) => converter.extensions)).not.toContain('pdf')
    expect(pdfConverters('kit.doc').some((converter) => converter.kit.id === 'kit.doc')).toBe(false)
    expect(pdfName('in/Q3 plan.pptx')).toBe('Q3 plan.pdf')
    expect(pdfName('notes')).toBe('notes.pdf')
  })

  it("runs the converting kit's export as its manifest says, and answers the PDF", async () => {
    engine.answer = JSON.stringify({ data: btoa('%PDF-1.7 deck') })
    const pdf = await convertToPdf('talks/Deck.pptx', new ArrayBuffer(4), 'kit.pdf')
    expect(new TextDecoder().decode(pdf)).toBe('%PDF-1.7 deck')
    expect(engine.opened).toEqual([{ kit: 'kit.slide', name: 'Deck.pptx' }])
    expect(engine.shared).toEqual([`${window.location.origin}/kits/resources/`])
    expect(engine.executed).toEqual([{ command: 'file.export', params: { format: 'pdf' } }])
    engine.answer = JSON.stringify({ data: btoa('not a pdf') })
    await expect(convertToPdf('a.docx', new ArrayBuffer(4))).rejects.toThrow(/no PDF/)
    await expect(convertToPdf('a.unknownext', new ArrayBuffer(4))).rejects.toThrow(/no kit/)
  })
})
