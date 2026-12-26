import { useCallback, useEffect, useId, useMemo, useRef, useState, type JSX } from 'react'
import { cn } from '@/lib/cn'
import { Button, IconButton, useDialogFocus } from '@kition/tessera/ui'
import { AiModelsPane } from '@/features/settings/AiModelsPane'
import { LocalAgentsSection } from '@/features/settings/LocalAgentsSection'
import { NetworkSettings } from '@/features/settings/NetworkSettings'
import { useTranslation } from '@/i18n'
import { ArrowLeftIcon as ArrowLeft, MenuIcon as Menu } from '@kition/tessera/icons/react'
import {
  isAdvancedSettingsSection,
  type SettingsRowKey,
  type SettingsSectionKey,
} from '@/features/settings/sections/sectionRegistry'
import type { SettingsSearchResult } from '@/features/settings/search/settingsIndex'
import { AboutSettings } from '@/features/settings/sections/AboutSettings'
import { AccountSettings } from '@/features/settings/sections/AccountSettings'
import { AiAppsSettings } from '@/features/settings/sections/AiAppsSettings'
import { DeveloperSettings } from '@/features/settings/sections/DeveloperSettings'
import { DisplaySettings } from '@/features/settings/sections/DisplaySettings'
import { ExtensionsSettings } from '@/features/settings/sections/ExtensionsSettings'
import { FilesSettings } from '@/features/settings/sections/FilesSettings'
import { GeneralSettings } from '@/features/settings/sections/GeneralSettings'
import { HelpSettings } from '@/features/settings/sections/HelpSettings'
import { KitsSettings } from '@/features/settings/sections/kits/KitsSettings'
import { NotificationsSettings } from '@/features/settings/sections/NotificationsSettings'
import { PrivacySettings } from '@/features/settings/sections/PrivacySettings'
import { ShortcutsSettings } from '@/features/settings/sections/ShortcutsSettings'
import { UpdatesSettings } from '@/features/settings/sections/UpdatesSettings'
import { SettingsShellContext, type SettingsPageTarget, type SettingsShell } from '@/features/settings/ui/settingsShell'
import { SettingsNavigation } from '@/features/settings/ui/SettingsNavigation'
import { SettingsSidebarHeader } from '@/features/settings/ui/SettingsSidebarHeader'
import { SettingsSearchResults, settingsResultId } from '@/features/settings/ui/SettingsSearchResults'
import { useRevealSettingsRow } from '@/features/settings/ui/useRevealSettingsRow'
import { useSettingsSearch } from '@/features/settings/ui/useSettingsSearch'
import { setSettingsLeaveGuard } from '@/features/settings/openSettings'

const pages: Record<SettingsSectionKey, () => JSX.Element> = {
  general: GeneralSettings,
  display: DisplaySettings,
  models: AiModelsPane,
  agents: LocalAgentsSection,
  apps: AiAppsSettings,
  account: AccountSettings,
  files: FilesSettings,
  notifications: NotificationsSettings,
  shortcuts: ShortcutsSettings,
  updates: UpdatesSettings,
  privacy: PrivacySettings,
  network: NetworkSettings,
  kits: KitsSettings,
  extensions: ExtensionsSettings,
  developer: DeveloperSettings,
  help: HelpSettings,
  about: AboutSettings,
}

type DesktopSettingsPageProps = {
  initialSection?: SettingsSectionKey
  /** The row to show on `initialSection` (scrolled to, focused and tinted). */
  initialRow?: SettingsRowKey
  /** What the person came to do; the page may use it (Models & providers: the provider). */
  intent?: string
  /** A new number asks again for `initialSection` and `initialRow` (Settings opened again while open). */
  request?: number
  /** Back or Esc: returns to the view Settings opened from. */
  onClose?: () => void
}

/** The URL of Settings at `page` (and `row`), while Settings is the URL's view. */
function replaceSettingsUrl(page: SettingsSectionKey, row?: string) {
  if (typeof window === 'undefined' || window.location.pathname !== '/settings') return
  const params = new URLSearchParams({ section: page })
  if (row) params.set('row', row)
  window.history.replaceState(window.history.state, '', `${window.location.pathname}?${params}`)
}

let nextTargetId = 0

function targetOf(row: string | undefined, intent?: string): SettingsPageTarget | null {
  return row || intent ? { row, intent, id: nextTargetId += 1 } : null
}

/**
 * Settings as a page over the whole window: Back (or Esc) returns to the workspace as it was. The
 * page is a modal dialog for assistive technology and the keyboard (the window behind is inert).
 * Below 1024px its navigation is a drawer. Every change applies at once; only a typed secret waits,
 * and leaving with one asks first. A query in the search replaces the navigation with its results;
 * Enter (or a click) opens a result's page and shows its row. Esc clears the query, then goes back in a
 * page that shows something over its first view (a kit), before it closes.
 */
export function DesktopSettingsPage({ initialSection, initialRow, intent, request, onClose }: DesktopSettingsPageProps = {}) {
  const dialogRef = useDialogFocus<HTMLElement>()
  const contentRef = useRef<HTMLDivElement>(null)
  const resultsId = useId()
  const { t } = useTranslation('settings')
  const [activeSection, setActiveSection] = useState<SettingsSectionKey>(() => initialSection || 'general')
  const [target, setTarget] = useState<SettingsPageTarget | null>(() => targetOf(initialRow, intent))
  const [navOpen, setNavOpen] = useState(false)
  const [advancedOpen, setAdvancedOpen] = useState(() => Boolean(initialSection && isAdvancedSettingsSection(initialSection)))
  const unsavedSecrets = useRef(new Set<string>())
  const [leaving, setLeaving] = useState<null | (() => void)>(null)
  const pageBack = useRef<(() => void) | null>(null)
  const search = useSettingsSearch(openResult)

  useRevealSettingsRow(contentRef, target)

  const shell = useMemo<SettingsShell>(() => ({
    setUnsavedSecret: (settingKey, unsaved) => {
      if (unsaved) unsavedSecrets.current.add(settingKey)
      else unsavedSecrets.current.delete(settingKey)
    },
    setBack: (back) => {
      pageBack.current = back
    },
    target,
  }), [target])

  /** Runs `leave` now, or after the person chooses Discard when a typed secret is not saved. */
  const guard = useCallback((leave: () => void) => {
    if (unsavedSecrets.current.size === 0) leave()
    else setLeaving(() => leave)
  }, [])
  // The other ways out of Settings (`leaveSettings`: a Help menu row, a checklist item) ask the same.
  useEffect(() => setSettingsLeaveGuard((leave) => guard(() => {
    unsavedSecrets.current.clear()
    leave()
  })), [guard])

  // Asked again while open (a deep link, the menu): the page, and the row on it.
  const firstRequest = useRef(true)
  useEffect(() => {
    if (firstRequest.current) {
      firstRequest.current = false
      return
    }
    if (!initialSection) return
    setActiveSection(initialSection)
    setTarget(targetOf(initialRow, intent))
  }, [initialSection, initialRow, intent, request])

  useEffect(() => {
    if (isAdvancedSettingsSection(activeSection)) {
      setAdvancedOpen(true)
    }
    contentRef.current?.scrollTo?.({ top: 0 })
  }, [activeSection])

  /** Opens `page` (asking first when a typed secret would be lost) and shows `row` on it. */
  function show(page: SettingsSectionKey, row?: SettingsRowKey) {
    setNavOpen(false)
    const reveal = () => {
      setTarget(targetOf(row))
      replaceSettingsUrl(page, row)
    }
    if (page === activeSection) {
      if (row) reveal()
      else contentRef.current?.scrollTo?.({ top: 0 })
      return
    }
    guard(() => {
      unsavedSecrets.current.clear()
      setActiveSection(page)
      reveal()
    })
  }

  function openResult(result: SettingsSearchResult) {
    show(result.page, result.row)
  }

  const requestClose = useCallback(() => {
    guard(() => onClose?.())
  }, [guard, onClose])

  const { search: query, setSearch, focus: focusSearch } = search
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (event.defaultPrevented) return
      // ⌘F or Ctrl+F: the settings search.
      if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'f') {
        event.preventDefault()
        focusSearch()
        return
      }
      if (event.key !== 'Escape') return
      // A dialog of a page (the sample data, a confirmation) closes itself first.
      if (document.querySelector('.settings-dialog-stage')) return
      event.preventDefault()
      if (leaving) setLeaving(null)
      else if (navOpen) setNavOpen(false)
      else if (query) setSearch('')
      else if (pageBack.current) pageBack.current()
      else requestClose()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [focusSearch, leaving, navOpen, query, requestClose, setSearch])

  const Page = pages[activeSection]
  const activeResult = search.results[search.active]

  return (
    <section
      className="settings-page"
      ref={dialogRef}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-title"
      data-testid="settings-page"
    >
      <header className="settings-page-topbar">
        <Button size="sm" variant="ghost" className="settings-back-button" onClick={requestClose}>
          <ArrowLeft className="size-4" aria-hidden="true" />
          {t('page.back')}
        </Button>
        <IconButton
          icon={Menu}
          size="sm"
          className="settings-nav-toggle"
          label={navOpen ? t('page.hideNavigation') : t('page.showNavigation')}
          aria-expanded={navOpen}
          onClick={() => setNavOpen((open) => !open)}
        />
      </header>
      <div className={cn('settings-shell', navOpen && 'is-nav-open')}>
        <aside className="settings-sidebar-panel">
          <SettingsSidebarHeader
            search={search.search}
            onSearchChange={search.setSearch}
            inputRef={search.inputRef}
            onSearchKeyDown={search.onKeyDown}
            resultsId={search.query && search.results.length ? resultsId : undefined}
            activeResultId={search.query && activeResult ? settingsResultId(resultsId, activeResult) : undefined}
          />
          {search.query ? (
            <SettingsSearchResults
              id={resultsId}
              query={search.search}
              results={search.results}
              active={search.active}
              onActiveChange={search.setActive}
              onOpen={openResult}
              onClear={search.clear}
            />
          ) : (
            <SettingsNavigation
              activeSection={activeSection}
              advancedOpen={advancedOpen}
              onAdvancedOpenChange={setAdvancedOpen}
              onSelect={(section) => show(section)}
            />
          )}
        </aside>
        {navOpen ? <div className="settings-nav-backdrop" aria-hidden="true" onClick={() => setNavOpen(false)} /> : null}
        <div className="settings-page-content" ref={contentRef}>
          <div className="settings-page-column">
            {leaving ? (
              <div className="settings-leave-prompt" role="alertdialog" aria-labelledby="settings-leave-title" aria-describedby="settings-leave-message">
                <div>
                  <strong id="settings-leave-title">{t('leave.title')}</strong>
                  <p id="settings-leave-message">{t('leave.message')}</p>
                </div>
                <div className="settings-leave-actions">
                  <Button size="sm" variant="secondary" onClick={() => setLeaving(null)} data-dialog-initial-focus>{t('leave.stay')}</Button>
                  <Button
                    size="sm"
                    variant="danger"
                    onClick={() => {
                      const leave = leaving
                      setLeaving(null)
                      unsavedSecrets.current.clear()
                      leave()
                    }}
                  >
                    {t('leave.discard')}
                  </Button>
                </div>
              </div>
            ) : null}
            <SettingsShellContext.Provider value={shell}>
              <Page key={activeSection} />
            </SettingsShellContext.Provider>
          </div>
        </div>
      </div>
    </section>
  )
}
