import { getCurrentLocale } from '@/i18n'

const MEGABYTE = 1024 * 1024

function amount(bytes: number) {
  return Number.isFinite(bytes) && bytes > 0 ? bytes : 0
}

function format(locale: string, unit: string, value: number, fractionDigits: number) {
  return new Intl.NumberFormat(locale, {
    style: 'unit',
    unit,
    minimumFractionDigits: fractionDigits,
    maximumFractionDigits: fractionDigits,
  }).format(value)
}

/**
 * A download's size in the interface language's units: `5.0 MB`, `512 kB` in English. The
 * language is the one the window shows (`getCurrentLocale`), not i18next's `resolvedLanguage`,
 * which stays English after a start in another language.
 */
export function formatUpdateBytes(bytes: number, locale: string = getCurrentLocale()) {
  const value = amount(bytes)
  return value >= MEGABYTE ? format(locale, 'megabyte', value / MEGABYTE, 1) : format(locale, 'kilobyte', value / 1024, 0)
}

/** A download's speed in the interface language's units: `2.0 MB/s`, `512 kB/s` in English. */
export function formatUpdateRate(bytesPerSecond: number, locale: string = getCurrentLocale()) {
  const value = amount(bytesPerSecond)
  return value >= MEGABYTE
    ? format(locale, 'megabyte-per-second', value / MEGABYTE, 1)
    : format(locale, 'kilobyte-per-second', value / 1024, 0)
}
