import { SearchIcon as Search } from '@kition/tessera/icons/react'
import { useTranslation } from '@/i18n'

type SettingsSidebarHeaderProps = {
  search: string
  onSearchChange: (value: string) => void
}

/** The navigation's head: the Settings title (which names the page's dialog) and the search field. */
export function SettingsSidebarHeader({ search, onSearchChange }: SettingsSidebarHeaderProps) {
  const { t } = useTranslation('settings')
  return (
    <div className="settings-sidebar-header">
      <h1 id="settings-title" className="settings-sidebar-title">{t('sidebar.title')}</h1>
      <label className="settings-sidebar-search">
        <Search className="size-4" aria-hidden="true" />
        <input
          type="search"
          value={search}
          onChange={(event) => onSearchChange(event.target.value)}
          placeholder={t('sidebar.searchPlaceholder')}
          aria-label={t('sidebar.searchPlaceholder')}
          data-dialog-initial-focus
        />
      </label>
    </div>
  )
}
