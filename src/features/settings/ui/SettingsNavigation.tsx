import type { JSX } from 'react'
import { ChevronDownIcon as ChevronDown, SlidersHorizontalIcon as SlidersHorizontal } from '@kition/tessera/icons/react'
import { cn } from '@/lib/cn'
import { useTranslation } from '@/i18n'
import {
  advancedSettingsSections,
  primarySettingsSections,
  type SettingsSectionDefinition,
  type SettingsSectionKey,
} from '@/features/settings/sections/sectionRegistry'

/** The navigation groups with a heading, in order; the others have none. */
const headedGroups = { ai: 'navGroups.ai', account: 'navGroups.account', app: 'navGroups.app' } as const

const before = primarySettingsSections.filter((section) => section.group !== 'help' && section.group !== 'about')
const after = primarySettingsSections.filter((section) => section.group === 'help' || section.group === 'about')

type SettingsNavigationProps = {
  activeSection: SettingsSectionKey
  advancedOpen: boolean
  onAdvancedOpenChange: (open: boolean) => void
  onSelect: (section: SettingsSectionKey) => void
}

/** The settings pages by group, Advanced as a group that opens, then Help & feedback and About. */
export function SettingsNavigation({ activeSection, advancedOpen, onAdvancedOpenChange, onSelect }: SettingsNavigationProps) {
  const { t } = useTranslation('settings')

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
          onSelect(section.key)
        }}
        aria-current={active ? 'page' : undefined}
      >
        <SectionIcon className="size-4" />
        <strong>{t(`sections.${section.key}.label`)}</strong>
      </button>
    )
  }

  const items: JSX.Element[] = []
  let group: string | null = null
  for (const section of before) {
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

  return (
    <nav className="settings-nav-list" aria-label={t('sidebar.categoriesLabel')}>
      {items}
      <div className="settings-nav-advanced">
        <button
          type="button"
          className="settings-nav-button settings-nav-disclosure"
          aria-expanded={advancedOpen}
          onClick={() => onAdvancedOpenChange(!advancedOpen)}
        >
          <SlidersHorizontal className="size-4" />
          <strong>{t('sections.advanced.label')}</strong>
          <ChevronDown className={cn('settings-nav-chevron size-4', advancedOpen && 'rotate-180')} />
        </button>
        {advancedOpen ? (
          <div className="settings-nav-children">
            {advancedSettingsSections.map((section) => renderSectionButton(section, true))}
          </div>
        ) : null}
      </div>
      {after.map((section) => renderSectionButton(section))}
    </nav>
  )
}
