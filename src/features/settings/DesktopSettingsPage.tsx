import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from 'react'
import { cn } from '@/lib/cn'
import { Button, IconButton, useDialogFocus } from '@kition/tessera/ui'
import { AiModelsPane } from '@/features/settings/AiModelsPane'
import { LocalAgentsSection } from '@/features/settings/LocalAgentsSection'
import { NetworkSettings } from '@/features/settings/NetworkSettings'
import { useTranslation } from '@/i18n'
import {
  ArrowLeftIcon as ArrowLeft,
  ChevronDownIcon as ChevronDown,
  MenuIcon as Menu,
  SlidersHorizontalIcon as SlidersHorizontal,
} from '@kition/tessera/icons/react'
import {
  advancedSettingsSections,
  type SettingsSectionDefinition,
  type SettingsSectionKey,
} from '@/features/settings/sections/sectionRegistry'
import { buildSettingsSearchIndex, filterSettingsSections } from '@/features/settings/sections/settingsSearch'
import { AboutSettings } from '@/features/settings/sections/AboutSettings'
import { AccountSettings } from '@/features/settings/sections/AccountSettings'
import { DeveloperSettings } from '@/features/settings/sections/DeveloperSettings'
import { DisplaySettings } from '@/features/settings/sections/DisplaySettings'
import { ExtensionsSettings } from '@/features/settings/sections/ExtensionsSettings'
import { FilesSettings } from '@/features/settings/sections/FilesSettings'
import { GeneralSettings } from '@/features/settings/sections/GeneralSettings'
import { HelpSettings } from '@/features/settings/sections/HelpSettings'
import { PrivacySettings } from '@/features/settings/sections/PrivacySettings'
import { UpdatesSettings } from '@/features/settings/sections/UpdatesSettings'
import { SettingsShellContext, type SettingsShell } from '@/features/settings/ui/settingsShell'
import { SettingsSidebarHeader } from '@/features/settings/ui/SettingsSidebarHeader'

export type { SettingsSectionKey } from '@/features/settings/sections/sectionRegistry'

const pages: Record<SettingsSectionKey, () => JSX.Element> = {
  general: GeneralSettings,
  display: DisplaySettings,
  models: AiModelsPane,
  agents: LocalAgentsSection,
  account: AccountSettings,
  files: FilesSettings,
  updates: UpdatesSettings,
  privacy: PrivacySettings,
  network: NetworkSettings,
  extensions: ExtensionsSettings,
  developer: DeveloperSettings,
  help: HelpSettings,
  about: AboutSettings,
}

/** The navigation groups with a heading, in order; the others have none. */
const headedGroups = { ai: 'navGroups.ai', account: 'navGroups.account', app: 'navGroups.app' } as const

type DesktopSettingsPageProps = {
  initialSection?: SettingsSectionKey
  /** Back or Esc: returns to the view Settings opened from. */
  onClose?: () => void
}

/**
 * Settings as a page over the whole window: Back (or Esc) returns to the workspace as it was. The
 * page is a modal dialog for assistive technology and the keyboard (the window behind is inert).
 * Below 1024px its navigation is a drawer. Every change applies at once; only a typed secret waits,
 * and leaving with one asks first.
 */
export function DesktopSettingsPage({ initialSection, onClose }: DesktopSettingsPageProps = {}) {
  const dialogRef = useDialogFocus<HTMLElement>()
  const contentRef = useRef<HTMLDivElement>(null)
  const { t, i18n } = useTranslation('settings')
  const [activeSection, setActiveSection] = useState<SettingsSectionKey>(() => initialSection || 'general')
  const [search, setSearch] = useState('')
  const [navOpen, setNavOpen] = useState(false)
  const [advancedOpen, setAdvancedOpen] = useState(() => (
    advancedSettingsSections.some((section) => section.key === initialSection)
  ))
  const unsavedSecrets = useRef(new Set<string>())
  const [leaving, setLeaving] = useState<null | (() => void)>(null)
  const searchIndex = useMemo(() => buildSettingsSearchIndex(t, i18n), [t, i18n, i18n.language])
  const query = search.trim().toLowerCase()
  const visible = filterSettingsSections(query, searchIndex, t('sections.advanced.label'))
  const showAdvancedGroup = visible.advanced.length > 0
  const showAdvancedChildren = showAdvancedGroup && (advancedOpen || Boolean(query))
  const hasVisibleSections = visible.main.length > 0 || visible.about !== undefined || visible.advanced.length > 0

  const shell = useMemo<SettingsShell>(() => ({
    setUnsavedSecret: (settingKey, unsaved) => {
      if (unsaved) unsavedSecrets.current.add(settingKey)
      else unsavedSecrets.current.delete(settingKey)
    },
  }), [])

  /** Runs `leave` now, or after the person chooses Discard when a typed secret is not saved. */
  const guard = useCallback((leave: () => void) => {
    if (unsavedSecrets.current.size === 0) leave()
    else setLeaving(() => leave)
  }, [])

  useEffect(() => {
    if (!initialSection) return
    setActiveSection((current) => (current === initialSection ? current : initialSection))
  }, [initialSection])

  useEffect(() => {
    if (advancedSettingsSections.some((section) => section.key === activeSection)) {
      setAdvancedOpen(true)
    }
    contentRef.current?.scrollTo?.({ top: 0 })
  }, [activeSection])

  function switchSection(section: SettingsSectionKey) {
    setNavOpen(false)
    if (section === activeSection) return
    guard(() => {
      unsavedSecrets.current.clear()
      setActiveSection(section)
      if (typeof window !== 'undefined' && window.location.pathname === '/settings') {
        window.history.replaceState(window.history.state, '', `${window.location.pathname}?section=${section}`)
      }
    })
  }

  const requestClose = useCallback(() => {
    guard(() => onClose?.())
  }, [guard, onClose])

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented) return
      // A dialog of a page (the sample data, a confirmation) closes itself first.
      if (document.querySelector('.settings-dialog-stage')) return
      event.preventDefault()
      if (leaving) setLeaving(null)
      else if (navOpen) setNavOpen(false)
      else requestClose()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [leaving, navOpen, requestClose])

  function renderSectionButton(section: SettingsSectionDefinition, child = false) {
    const SectionIcon = section.icon
    const active = activeSection === section.key
    return (
      <button
        key={section.key}
        type="button"
        className={cn('settings-nav-button', child && 'is-child', active && 'is-active')}
        onClick={(event) => {
          event.stopPropagation()
          switchSection(section.key)
        }}
        aria-current={active ? 'page' : undefined}
      >
        <SectionIcon className="size-4" />
        <strong>{t(`sections.${section.key}.label`)}</strong>
      </button>
    )
  }

  function renderGroup(sections: SettingsSectionDefinition[]) {
    const items: JSX.Element[] = []
    let group: string | null = null
    for (const section of sections) {
      if (section.group !== group) {
        group = section.group
        if (group in headedGroups) {
          items.push(
            <p key={`group-${group}`} className="settings-nav-group-label">
              {t(headedGroups[group as keyof typeof headedGroups])}
            </p>,
          )
        }
      }
      items.push(renderSectionButton(section))
    }
    return items
  }

  const Page = pages[activeSection]
  const before = visible.main.filter((section) => section.group !== 'help')
  const after = visible.main.filter((section) => section.group === 'help')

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
          <SettingsSidebarHeader search={search} onSearchChange={setSearch} />
          <nav className="settings-nav-list" aria-label={t('sidebar.categoriesLabel')}>
            {!hasVisibleSections ? (
              <p className="px-3 py-2 text-sm text-muted-foreground">{t('sidebar.noMatches')}</p>
            ) : (
              <>
                {renderGroup(before)}
                {showAdvancedGroup ? (
                  <div className="settings-nav-advanced">
                    <button
                      type="button"
                      className="settings-nav-button settings-nav-disclosure"
                      aria-expanded={showAdvancedChildren}
                      onClick={() => setAdvancedOpen((current) => !current)}
                    >
                      <SlidersHorizontal className="size-4" />
                      <strong>{t('sections.advanced.label')}</strong>
                      <ChevronDown className={cn('settings-nav-chevron size-4', showAdvancedChildren && 'rotate-180')} />
                    </button>
                    {showAdvancedChildren ? (
                      <div className="settings-nav-children">
                        {visible.advanced.map((section) => renderSectionButton(section, true))}
                      </div>
                    ) : null}
                  </div>
                ) : null}
                {after.map((section) => renderSectionButton(section))}
                {visible.about ? renderSectionButton(visible.about) : null}
              </>
            )}
          </nav>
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
