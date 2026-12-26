import { expect, it, vi } from 'vitest'
import type { KitsFontList } from '@/api/generated/kits'

const answer: KitsFontList = { fontFamilies: [{ fontFamily: 'Songti SC', localNames: ['宋体-簡', '宋体-简'] }, { fontFamily: 'Inter' }] }
vi.mock('@/services/runtimeAuth', () => ({ runtimeFetch: async () => new Response(JSON.stringify({ data: answer })) }))

import { COMPUTER_FONTS } from './computerFonts'

it('gives a kit the name of a family in another language, as the kits read it', async () => {
  expect(await COMPUTER_FONTS.list()).toEqual({ fontFamilies: [{ fontFamily: 'Songti SC', localName: '宋体-簡' }, { fontFamily: 'Inter' }] })
})
