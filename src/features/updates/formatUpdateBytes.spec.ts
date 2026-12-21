import i18next from 'i18next'
import { afterEach, describe, expect, it } from 'vitest'
import { formatUpdateBytes, formatUpdateRate } from './formatUpdateBytes'

function french(unit: string, value: number, fractionDigits: number) {
  return new Intl.NumberFormat('fr-FR', {
    style: 'unit',
    unit,
    minimumFractionDigits: fractionDigits,
    maximumFractionDigits: fractionDigits,
  }).format(value)
}

describe('formatUpdateBytes', () => {
  it('writes sizes and speeds in the units of the interface language', () => {
    expect(formatUpdateBytes(5 * 1024 * 1024, 'en-US')).toBe('5.0 MB')
    expect(formatUpdateBytes(512 * 1024, 'en-US')).toBe('512 kB')
    expect(formatUpdateRate(2 * 1024 * 1024, 'en-US')).toBe('2.0 MB/s')
    expect(formatUpdateBytes(5 * 1024 * 1024, 'fr-FR')).toBe(new Intl.NumberFormat('fr-FR', { style: 'unit', unit: 'megabyte', minimumFractionDigits: 1 }).format(5))
    expect(formatUpdateBytes(5 * 1024 * 1024, 'fr-FR')).not.toContain('MB')
  })

  it('reads a missing or negative amount as nothing', () => {
    expect(formatUpdateBytes(Number.NaN, 'en-US')).toBe('0 kB')
    expect(formatUpdateRate(-1, 'en-US')).toBe('0 kB/s')
  })
})

describe('formatUpdateBytes after a start in another language', () => {
  afterEach(async () => {
    await i18next.changeLanguage('en-US')
  })

  it('uses the language the window shows, not the one i18next resolved before its texts loaded', async () => {
    // A window that starts in French is set to fr-FR before the French texts are loaded, so
    // i18next's resolvedLanguage stays en-US for the whole session.
    await i18next.changeLanguage('fr-FR')
    expect(i18next.resolvedLanguage).toBe('en-US')

    expect(formatUpdateBytes(5 * 1024 * 1024)).toBe(french('megabyte', 5, 1))
    expect(formatUpdateRate(512 * 1024)).toBe(french('kilobyte-per-second', 512, 0))
    expect(formatUpdateBytes(5 * 1024 * 1024)).not.toContain('MB')
  })
})
