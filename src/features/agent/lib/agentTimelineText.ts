import type { Locale } from '@/i18n/types'

export function compactAgentRunDetail(value: string, locale: Locale) {
  const normalized = sanitizeAgentVisibleDetail(value, locale).replace(/\s+/g, ' ').trim()
  return normalized.length > 160 ? `${normalized.slice(0, 160)}...` : normalized
}

export function sanitizeAgentVisibleDetail(value: string, _locale: Locale) {
  return String(value || '').trim()
}

