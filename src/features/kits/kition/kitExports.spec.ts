import { describe, expect, it } from 'vitest'
import { kitExports } from './kitExports'

const FROM = 'Reports/Plan.docx'
/** Which kit edits a path: `.kdoc` and `.docx` are Doc's, `.pdf` another kit's. */
const kitOf = (path: string) => (/\.(kdoc|docx)$/.test(path) ? 'kit.doc' : path.endsWith('.pdf') ? 'kit.pdf' : undefined)

function frame() {
  let revision = 3
  const exports = kitExports({ kitId: 'kit.doc', revision: () => revision, kitOf })
  return { exports, edit: () => (revision += 1) }
}

describe('kitExports', () => {
  it('opens an export of the kit’s own format in the document’s place, named from the root or from the document’s folder', () => {
    const { exports } = frame()
    exports.add('Reports/Plan.kdoc')
    expect(exports.paths.has('Reports/Plan.kdoc')).toBe(true)
    expect(exports.replacement({ link: { path: '/Reports/Plan.kdoc' }, placement: 'tab' }, FROM)).toBe('Reports/Plan.kdoc')
    expect(exports.replacement({ link: { path: 'Plan.kdoc' }, placement: 'tab' }, FROM)).toBe('Reports/Plan.kdoc')
    expect(exports.replacement({ link: { path: '../Reports/./Plan.kdoc' } }, FROM)).toBe('Reports/Plan.kdoc')
  })

  it('opens as a link a file it did not export, one of another kit, one edited since, or one asked beside', () => {
    const { exports, edit } = frame()
    expect(exports.replacement({ link: { path: '/Reports/Plan.kdoc' }, placement: 'tab' }, FROM)).toBeNull()
    exports.add('Reports/Plan.pdf')
    expect(exports.replacement({ link: { path: '/Reports/Plan.pdf' }, placement: 'tab' }, FROM)).toBeNull()
    exports.add('Reports/Plan.kdoc')
    expect(exports.replacement({ link: { path: '/Reports/Plan.kdoc' }, placement: 'beside' }, FROM)).toBeNull()
    expect(exports.replacement({ link: { name: 'Plan' }, placement: 'tab' }, FROM)).toBeNull()
    expect(exports.replacement({ link: { path: '../../Plan.kdoc' }, placement: 'tab' }, FROM)).toBeNull()
    edit()
    expect(exports.replacement({ link: { path: '/Reports/Plan.kdoc' }, placement: 'tab' }, FROM)).toBeNull()
    // Exported again after the edit, the new file takes the tab.
    exports.add('Reports/Plan.kdoc')
    expect(exports.replacement({ link: { path: '/Reports/Plan.kdoc' }, placement: 'tab' }, FROM)).toBe('Reports/Plan.kdoc')
  })

  it('never replaces the document with itself', () => {
    const { exports } = frame()
    exports.add(FROM)
    expect(exports.replacement({ link: { path: `/${FROM}` }, placement: 'tab' }, FROM)).toBeNull()
  })
})
