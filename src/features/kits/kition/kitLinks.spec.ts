import { afterEach, describe, expect, it } from 'vitest'
import { forgetKitLinks, kitLinkPaths, setKitLinks } from './kitLinks'

describe('the links an open document reported', () => {
  afterEach(() => forgetKitLinks('films/Cut.kfilm'))

  it('keeps the latest set by document, each path once, and forgets it when the editor closes', () => {
    expect(kitLinkPaths('films/Cut.kfilm')).toEqual([])
    setKitLinks('films/Cut.kfilm', [
      { id: 'item:8', kind: 'media', target: { path: '../clips/a.mov' } },
      { id: 'item:8/proxy', kind: 'media', target: { path: '../proxies/a.mp4' } },
      { id: 'item:9', kind: 'media', target: { path: '../clips/a.mov' } },
      { id: 'l1', kind: 'link', target: { name: 'Plan' } },
    ])
    expect(kitLinkPaths('films/Cut.kfilm')).toEqual(['../clips/a.mov', '../proxies/a.mp4'])
    setKitLinks('films/Cut.kfilm', [])
    expect(kitLinkPaths('films/Cut.kfilm')).toEqual([])
    setKitLinks('films/Cut.kfilm', [{ id: 'item:8', kind: 'media', target: { path: '../clips/a.mov' } }])
    forgetKitLinks('films/Cut.kfilm')
    expect(kitLinkPaths('films/Cut.kfilm')).toEqual([])
  })
})
