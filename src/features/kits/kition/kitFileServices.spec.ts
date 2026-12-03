import { describe, expect, it, vi } from 'vitest'

const assets = vi.hoisted(() => ({ putAsset: vi.fn(), getAsset: vi.fn() }))
vi.mock('@/services/desktopClient/assetStore', () => assets)

import { kitAssetServices, kitFileServices, type KitFileActions } from './kitFileServices'

type Run = (params?: unknown) => Promise<unknown>

describe('kitFileServices', () => {
  it('offers no File menu service without the workspace flows (a preview, an untitled document)', () => {
    expect(kitFileServices(undefined, () => undefined)).toEqual({})
  })

  it('offers only the flows the frame had when it mounted', () => {
    const services = kitFileServices({ move: async () => true, delete: async () => true }, () => undefined)
    expect(Object.keys(services).sort()).toEqual(['file.delete', 'file.move'])
  })

  it('runs the flow the frame has when asked, and answers done', async () => {
    const mounted: KitFileActions = { newDocument: vi.fn(async () => true), move: vi.fn(async () => true), reveal: vi.fn(async () => true), delete: vi.fn(async () => true) }
    const later: KitFileActions = { newDocument: vi.fn(async () => true), move: vi.fn(async () => false), reveal: vi.fn(async () => true), delete: vi.fn(async () => false) }
    const services = kitFileServices(mounted, () => later) as Record<string, Run>
    await expect(services['file.new']({})).resolves.toEqual({ done: true })
    await expect(services['file.move']({})).resolves.toEqual({ done: false })
    await expect(services['file.reveal']({})).resolves.toEqual({ done: true })
    await expect(services['file.delete']({})).resolves.toEqual({ done: false })
    expect(later.newDocument).toHaveBeenCalledOnce()
    expect(later.move).toHaveBeenCalledOnce()
    expect(later.delete).toHaveBeenCalledOnce()
    expect(mounted.newDocument).not.toHaveBeenCalled()
  })

  it('serves file.history when the workspace offers the version history, answering whether it opened', async () => {
    const shown = vi.fn(async () => true)
    const services = kitFileServices({ history: shown }, () => ({ history: shown })) as Record<string, Run>
    expect(Object.keys(services)).toEqual(['file.history'])
    await expect(services['file.history']({})).resolves.toEqual({ done: true })
    expect(shown).toHaveBeenCalledOnce()
    const none = kitFileServices({ history: shown }, () => ({ history: async () => false })) as Record<string, Run>
    await expect(none['file.history']({})).resolves.toEqual({ done: false })
    expect(kitFileServices({ move: async () => true }, () => undefined)).not.toHaveProperty('file.history')
  })

  it('answers not done when the flow went away since', async () => {
    const services = kitFileServices({ delete: async () => true }, () => undefined) as Record<string, Run>
    await expect(services['file.delete']({})).resolves.toEqual({ done: false })
  })

  it('renames with the kit\'s name as a suggestion, and answers the new name or null', async () => {
    const rename = vi.fn(async (suggested?: string) => (suggested ? `${suggested}.kslide` : null))
    const services = kitFileServices({ rename }, () => ({ rename }))
    await expect(services['file.rename']!({ name: 'Plan' })).resolves.toEqual({ name: 'Plan.kslide' })
    expect(rename).toHaveBeenLastCalledWith('Plan')
    await expect(services['file.rename']!({})).resolves.toEqual({ name: null })
  })
})

describe('kitAssetServices', () => {
  const HASH = 'a'.repeat(64)

  it('serves asset.get to every frame and asset.put only to an editable one', () => {
    expect(Object.keys(kitAssetServices({ readOnly: true })).sort()).toEqual(['asset.get'])
    expect(Object.keys(kitAssetServices({ readOnly: false })).sort()).toEqual(['asset.get', 'asset.put'])
  })

  it('routes asset.put and asset.get to the workspace\'s asset store', async () => {
    assets.putAsset.mockResolvedValueOnce(HASH)
    const bytes = new Uint8Array([1, 2, 3]).buffer
    const services = kitAssetServices({ readOnly: false }) as Record<string, Run>
    await expect(services['asset.put']({ bytes, mime: 'image/png', name: 'beach.png' })).resolves.toEqual({ hash: HASH })
    expect(assets.putAsset).toHaveBeenCalledWith(bytes, 'image/png')
    assets.getAsset.mockResolvedValueOnce({ bytes, mime: 'image/png' }).mockResolvedValueOnce(null)
    await expect(services['asset.get']({ hash: HASH })).resolves.toEqual({ asset: { bytes, mime: 'image/png' } })
    await expect(services['asset.get']({ hash: HASH })).resolves.toEqual({ asset: null })
    expect(assets.getAsset).toHaveBeenCalledWith(HASH)
  })

  it('offers Send a Copy only with its flow, and answers whether the copy was saved', async () => {
    expect(kitAssetServices({ readOnly: false })).not.toHaveProperty('file.sendCopy')
    const sendCopy = vi.fn(async () => true)
    const services = kitAssetServices({ readOnly: true, sendCopy }) as Record<string, Run>
    expect(Object.keys(services).sort()).toEqual(['asset.get', 'file.sendCopy'])
    await expect(services['file.sendCopy']({})).resolves.toEqual({ done: true })
    sendCopy.mockResolvedValueOnce(false)
    await expect(services['file.sendCopy']({})).resolves.toEqual({ done: false })
  })
})
