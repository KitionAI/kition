import { beforeAll, describe, expect, it } from 'vitest'

import { installKitCatalog, type KitManifest } from '@/lib/kitCatalog'
import { markdownToHtml } from '@/lib/markdown/markdownRenderer'
import { agentDocumentReference } from './agentDocumentReference'

// A kit no build ships, so nothing here leans on a real kit's manifest.
const INK: KitManifest = {
  id: 'kit.ink',
  name: 'Ink',
  engine: { module: 'ink_engine', class: 'InkFile' },
  formats: [{ id: 'ink', extensions: ['kink'], role: 'edit' }],
  agent: { prefix: 'ink' },
}
beforeAll(() => installKitCatalog([INK]))

/** What the link an agent wrote as `markdown` names, through the renderer that escapes its address. */
function linked(markdown: string) {
  const anchor = new DOMParser().parseFromString(markdownToHtml(markdown), 'text/html').querySelector('a')
  return agentDocumentReference(anchor?.getAttribute('href') || '')
}

describe('agentDocumentReference', () => {
  it.each([
    ['[Launch](Decks/Launch.kink)', null],
    ['[Launch](./Decks/Launch.kink)', null],
    ['[Title](<Decks/Launch.kink#objectId=title>)', { objectId: 'title' }],
    ['[Slide 3](<Decks/Launch.kink#slide=3>)', { slide: 3 }],
    ['[Page 2](<Decks/Launch.kink#page=2&objectId=a%26b>)', { page: 2, objectId: 'a&b' }],
    ['[Total](<Decks/Launch.kink#sheet=Q3 预算&cell=B4>)', { sheet: 'Q3 预算', cell: 'B4' }],
  ])('reads %s', (markdown, view) => {
    expect(linked(markdown)).toEqual({ path: 'Decks/Launch.kink', view })
  })

  it('keeps the document when its place is not understood', () => {
    expect(linked('[Launch](Decks/Launch.kink#title)')).toEqual({ path: 'Decks/Launch.kink', view: null })
    expect(linked('[Launch](Decks/Launch.kink#slide=last)')).toEqual({ path: 'Decks/Launch.kink', view: null })
    expect(linked('[Launch](Decks/Launch.kink#slide=0&color=red)')).toEqual({ path: 'Decks/Launch.kink', view: null })
  })

  it('names no place in a file no kit opens', () => {
    expect(linked('[Data](Data/raw.json#objectId=a)')).toEqual({ path: 'Data/raw.json', view: null })
  })

  it('reads a name with spaces, a percent sign, a quote or a number sign', () => {
    expect(linked('[a](<Q3/客户\'s plan 100%.kink#slide=2>)')).toEqual({ path: 'Q3/客户\'s plan 100%.kink', view: { slide: 2 } })
    expect(linked('[a](<Plan #2.kink>)')).toEqual({ path: 'Plan #2.kink', view: null })
    expect(linked('[a](<Plan #2.kink#slide=2>)')).toEqual({ path: 'Plan #2.kink', view: { slide: 2 } })
  })

  it.each([
    'https://example.test/Launch.kink#slide=3',
    '//example.test/Launch.kink',
    'mailto:launch.kink',
    '/etc/Launch.kink',
    'C:/Decks/Launch.kink',
    '../Launch.kink',
    'Decks/../../Launch.kink#slide=3',
    'Decks/%2e%2e/%2e%2e/Launch.kink',
    'src/main.rs',
    '#slide=3',
    '',
  ])('leaves %s alone', (href) => {
    expect(agentDocumentReference(href)).toBeNull()
  })
})
