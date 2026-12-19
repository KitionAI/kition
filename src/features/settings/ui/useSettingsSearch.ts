import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { useTranslation } from '@/i18n'
import { buildSettingsSearchIndex, filterSettingsSections } from '@/features/settings/sections/settingsSearch'
import { buildSettingsEntries, foldSearchText, searchSettings, type SettingsSearchResult } from '@/features/settings/search/settingsIndex'

/**
 * The settings search's state: the query, its ranked results (the declarative index first, then the
 * pages whose other text mentions it) and the active result. The keyboard stays in the field: ↑ ↓
 * Home End move, Enter opens (`onOpen`), Esc clears the query first.
 */
export function useSettingsSearch(onOpen: (result: SettingsSearchResult) => void) {
  const { t, i18n } = useTranslation('settings')
  const inputRef = useRef<HTMLInputElement>(null)
  const [search, setSearch] = useState('')
  const [active, setActive] = useState(0)
  const pageText = useMemo(() => buildSettingsSearchIndex(t, i18n), [t, i18n, i18n.language])
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const entries = useMemo(() => buildSettingsEntries(t), [t, i18n.language])
  const query = foldSearchText(search.trim())
  const advancedLabel = t('sections.advanced.label')
  const results = useMemo(() => {
    if (!query) return []
    const mentioned = filterSettingsSections(query, pageText, advancedLabel)
    const pages = [...mentioned.main, ...(mentioned.about ? [mentioned.about] : []), ...mentioned.advanced].map((section) => section.key)
    return searchSettings(search, entries, pages)
  }, [advancedLabel, entries, pageText, query, search])

  useEffect(() => {
    setActive(0)
  }, [query])

  function clear() {
    setSearch('')
    inputRef.current?.focus()
  }

  function focus() {
    inputRef.current?.focus()
    inputRef.current?.select()
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Escape' && search) {
      // Esc clears the search first; the next one closes Settings.
      event.preventDefault()
      setSearch('')
      return
    }
    if (!results.length) return
    const moves: Record<string, number> = {
      ArrowDown: Math.min(active + 1, results.length - 1),
      ArrowUp: Math.max(active - 1, 0),
      Home: 0,
      End: results.length - 1,
    }
    if (event.key in moves) {
      event.preventDefault()
      setActive(moves[event.key])
    } else if (event.key === 'Enter') {
      event.preventDefault()
      const result = results[Math.min(active, results.length - 1)]
      if (result) onOpen(result)
    }
  }

  return { inputRef, search, setSearch, query, results, active, setActive, clear, focus, onKeyDown }
}
