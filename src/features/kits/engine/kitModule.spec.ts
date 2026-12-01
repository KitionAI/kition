import { describe, expect, it, vi } from 'vitest'
import { createKitModuleDocument, type KitModuleDocument, type KitModuleManifest } from './kitModule'

const MANIFEST: KitModuleManifest = { kitId: 'kit.test', dir: 'test-ui', module: 'kition_test_kit', documentClass: 'TestDocument' }

/** A stand-in document: only its identity matters here. */
const doc = (made: string) => ({ made }) as unknown as KitModuleDocument

/** A kit module whose document class has `open` and `create`, and, when `blank`, the module-level `createBlankDocument`. */
function kitModule(blank: boolean) {
  const create = vi.fn((_name: string, _width: number, _height: number) => doc('create'))
  const createBlankDocument = vi.fn((_name: string, _width: number, _height: number) => doc('blank'))
  const module = {
    default: async () => undefined,
    TestDocument: { open: () => doc('open'), create },
    ...(blank ? { createBlankDocument } : {}),
  }
  return { module, create, createBlankDocument }
}

describe('createKitModuleDocument', () => {
  it("makes a person's New with the module's createBlankDocument, with create's arguments, and uses what it returns", () => {
    const { module, create, createBlankDocument } = kitModule(true)
    const made = createKitModuleDocument(module, MANIFEST, 'Untitled.ktable', 800, 600, 'blank')
    expect(createBlankDocument).toHaveBeenCalledExactlyOnceWith('Untitled.ktable', 800, 600)
    expect(made).toEqual(doc('blank'))
    expect(create).not.toHaveBeenCalled()
  })

  it("makes a person's New with the document class's create when the module has no createBlankDocument", () => {
    const { module, create } = kitModule(false)
    const made = createKitModuleDocument(module, MANIFEST, 'Untitled.ktable', 800, 600, 'blank')
    expect(create).toHaveBeenCalledExactlyOnceWith('Untitled.ktable', 800, 600)
    expect(made).toEqual(doc('create'))
  })

  it('makes every other new document (agents, links, from a file) with create, even when the module has createBlankDocument', () => {
    const { module, create, createBlankDocument } = kitModule(true)
    expect(createKitModuleDocument(module, MANIFEST, 'Data.ktable', 64, 40)).toEqual(doc('create'))
    expect(createKitModuleDocument(module, MANIFEST, 'Data.ktable', 64, 40, 'plain')).toEqual(doc('create'))
    expect(create).toHaveBeenCalledTimes(2)
    expect(createBlankDocument).not.toHaveBeenCalled()
  })
})
