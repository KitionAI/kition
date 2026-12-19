import { useEffect, useRef } from 'react'
import { Button } from '@kition/tessera/ui'
import { cn } from '@/lib/cn'
import { useTranslation } from '@/i18n'
import { settingsSections } from '@/features/settings/sections/sectionRegistry'
import type { SettingsSearchResult } from '@/features/settings/search/settingsIndex'

type SettingsSearchResultsProps = {
  id: string
  query: string
  results: readonly SettingsSearchResult[]
  active: number
  onActiveChange: (index: number) => void
  onOpen: (result: SettingsSearchResult) => void
  onClear: () => void
}

/** The DOM id of a result, for the search field's `aria-activedescendant`. */
export function settingsResultId(listId: string, result: SettingsSearchResult) {
  return `${listId}-${result.id.replace(/[^\w-]/g, '-')}`
}

/**
 * The search results in place of the navigation: each a page or a row, with where it is. The
 * keyboard stays in the search field (↑ ↓ Enter); a click opens one too. No result: "No settings
 * match “…”" and Clear search.
 */
export function SettingsSearchResults({ id, query, results, active, onActiveChange, onOpen, onClear }: SettingsSearchResultsProps) {
  const { t } = useTranslation('settings')
  const listRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const option = listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]')
    option?.scrollIntoView?.({ block: 'nearest' })
  }, [active])

  if (!results.length) {
    return (
      <div className="settings-search-empty" role="status" data-testid="settings-search-empty">
        <p>{t('search.noResults', { query: query.trim() })}</p>
        <Button size="sm" variant="secondary" onClick={onClear}>{t('search.clear')}</Button>
      </div>
    )
  }

  return (
    <div
      ref={listRef}
      id={id}
      role="listbox"
      aria-label={t('search.results')}
      className="settings-search-results"
      data-testid="settings-search-results"
    >
      {results.map((result, index) => {
        const Icon = settingsSections.find((section) => section.key === result.page)!.icon
        return (
          <div
            key={result.id}
            id={settingsResultId(id, result)}
            role="option"
            aria-selected={index === active}
            className={cn('settings-search-result', index === active && 'is-active')}
            data-page={result.page}
            data-row={result.row}
            data-testid="settings-search-result"
            // The search field keeps the keyboard.
            onMouseDown={(event) => event.preventDefault()}
            onMouseMove={() => { if (index !== active) onActiveChange(index) }}
            onClick={() => onOpen(result)}
          >
            <Icon className="size-4" aria-hidden="true" />
            <span className="settings-search-result-text">
              <strong>{result.title}</strong>
              {result.place ? <small>{result.place}</small> : null}
            </span>
          </div>
        )
      })}
    </div>
  )
}
