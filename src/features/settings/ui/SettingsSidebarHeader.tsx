import type { KeyboardEvent, RefObject } from 'react'
import { SearchIcon as Search } from '@kition/tessera/icons/react'
import { useTranslation } from '@/i18n'

type SettingsSidebarHeaderProps = {
  search: string
  onSearchChange: (value: string) => void
  inputRef?: RefObject<HTMLInputElement | null>
  /** The results' keys (↑ ↓ Enter) and Esc, which clears the query first. */
  onSearchKeyDown?: (event: KeyboardEvent<HTMLInputElement>) => void
  /** The results list while there is a query, and its active result. */
  resultsId?: string
  activeResultId?: string
}

/** The navigation's head: the Settings title (which names the page's dialog) and the search field. */
export function SettingsSidebarHeader({ search, onSearchChange, inputRef, onSearchKeyDown, resultsId, activeResultId }: SettingsSidebarHeaderProps) {
  const { t } = useTranslation('settings')
  return (
    <div className="settings-sidebar-header">
      <h1 id="settings-title" className="settings-sidebar-title">{t('sidebar.title')}</h1>
      <label className="settings-sidebar-search">
        <Search className="size-4" aria-hidden="true" />
        <input
          ref={inputRef}
          type="search"
          value={search}
          onChange={(event) => onSearchChange(event.target.value)}
          onKeyDown={onSearchKeyDown}
          placeholder={t('sidebar.searchPlaceholder')}
          aria-label={t('sidebar.searchPlaceholder')}
          aria-controls={resultsId}
          aria-activedescendant={activeResultId}
          autoComplete="off"
          spellCheck={false}
          data-dialog-initial-focus
          data-testid="settings-search"
        />
      </label>
    </div>
  )
}
