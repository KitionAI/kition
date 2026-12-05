/**
 * A count as a short label: as it is below `plainBelow` (1000 by default), else in thousands with
 * one decimal (1.2k, 12.3k) or in millions with two (1.99M), rounded, without trailing zeros.
 */
export function formatCompactCount(count: number, { plainBelow = 1000 }: { plainBelow?: number } = {}): string {
  const whole = Number.isFinite(count) ? Math.max(0, Math.round(count)) : 0
  const trim = (value: string) => value.replace(/\.?0+$/, '')
  if (whole < plainBelow) return String(whole)
  const thousands = Math.round(whole / 100) / 10
  if (thousands < 1000) return `${trim(thousands.toFixed(1))}k`
  return `${trim((Math.round(whole / 10_000) / 100).toFixed(2))}M`
}
