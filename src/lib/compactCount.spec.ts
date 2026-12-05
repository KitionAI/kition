import { describe, expect, it } from 'vitest'

import { formatCompactCount } from './compactCount'

describe('formatCompactCount', () => {
  it('keeps counts below the threshold, then k with one decimal and M with two', () => {
    expect(formatCompactCount(0)).toBe('0')
    expect(formatCompactCount(999)).toBe('999')
    expect(formatCompactCount(1000)).toBe('1k')
    expect(formatCompactCount(1234)).toBe('1.2k')
    expect(formatCompactCount(12_345)).toBe('12.3k')
    expect(formatCompactCount(999_999)).toBe('1M')
    expect(formatCompactCount(1_989_655)).toBe('1.99M')
    expect(formatCompactCount(9_999, { plainBelow: 10_000 })).toBe('9999')
    expect(formatCompactCount(12_345, { plainBelow: 10_000 })).toBe('12.3k')
  })
})
