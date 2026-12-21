import { describe, expect, it } from 'vitest'
import { formatUpdateBytes, formatUpdateRate } from './formatUpdateBytes'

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
