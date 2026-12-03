import { describe, expect, it, vi } from 'vitest'

import { kitFileServices, type KitFileActions } from './kitFileServices'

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
