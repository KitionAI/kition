import { describe, expect, it } from 'vitest'
import type { KitsSharedFile } from '@/api/kits'
import { sharedResources } from './sharedFileGroups'

function file(path: string | null, more: Partial<KitsSharedFile> = {}): KitsSharedFile {
  return { path, file: `fonts/${path ?? 'left'}`, size: 10, here: false, included: false, kits: ['alpha'], license: 'OFL-1.1', ...more }
}

describe('the files the kits share', () => {
  it('are one row for each resource, by kind, with all its files, kits and licences', () => {
    const kinds = sharedResources([
      file('instruments/grand-piano/C4.opus', { license: 'CC0-1.0', here: true }),
      file('fonts/noto-sans-sc/Regular.otf', { kits: ['beta'] }),
      file('fonts/noto-sans-sc/OFL.txt', { license: null, size: 1 }),
      file(null, { here: true, kits: [], license: null }),
    ])
    expect(kinds.map(({ kind, title }) => [kind, title])).toEqual([['fonts', 'Fonts'], ['instruments', 'Instruments']])
    expect(kinds[0].resources).toEqual([
      { id: 'fonts/noto-sans-sc', title: 'Noto Sans SC', files: 2, size: 11, licenses: ['OFL-1.1'], kits: ['alpha', 'beta'], standing: 'needs' },
    ])
    expect(kinds[1].resources[0]).toMatchObject({ title: 'Grand Piano', licenses: ['CC0-1.0'], standing: 'here' })
  })

  it('are here only when every file of the resource is', () => {
    const standing = (...files: Partial<KitsSharedFile>[]) =>
      sharedResources(files.map((each, index) => file(`fonts/a/${index}.ttf`, each)))[0].resources[0].standing
    expect(standing({ included: true }, { included: true })).toBe('included')
    expect(standing({ included: true }, { here: true })).toBe('here')
    expect(standing({ here: true }, {})).toBe('needs')
  })
})
