import {
  ArrowRightIcon as ArrowRight, BookOpenIcon as BookOpen, LayoutTemplateIcon as LayoutTemplate, SparklesIcon as Sparkles,
} from '@kition/tessera/icons/react'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

import { KitIcon } from '@/components/KitIcon'
import { KitionLogoMark } from '@/components/KitionLogoMark'
import { kitCreateGroups } from '@/features/workspace/components/kits/kitEditors'
import type { KitCreationItem } from '@/features/workspace/hooks/useKitCreations'

type WorkspaceEmptyStateProps = {
  /** One item per kit that makes new files, as the sidebar's create menu lists them. */
  kitCreations: readonly KitCreationItem[]
  /** A note from a template (the template dialog). */
  onCreateDocument: () => void
  onOpenAgent: () => void
  /** Getting Started's welcome note; none when the workspace does not have it. */
  onOpenWelcomeGuide?: () => void
  /** The Getting Started checklist, under the agent (it shows nothing once done or hidden). */
  checklist?: ReactNode
  /** The files opened last, under the agent (nothing when there are none). */
  recent?: ReactNode
  /** Three of the person's keyboard shortcuts, at the bottom. */
  shortcuts?: ReactNode
}

/**
 * The workspace's home while no tab is open: what Kition is, the welcome guide when Getting Started
 * has it, the agent, the recent files, the Getting Started checklist, a tile for every kit that makes
 * new files, in the create menu's groups and order (`kits/menu.json`, the order `kitCreations` comes
 * in), and three keyboard shortcuts.
 */
export function WorkspaceEmptyState({
  kitCreations,
  onCreateDocument,
  onOpenAgent,
  checklist,
  recent,
  shortcuts,
  onOpenWelcomeGuide,
}: WorkspaceEmptyStateProps) {
  const { t } = useTranslation('workspace')

  const groups = kitCreateGroups()
    .map((group) => ({ group, items: kitCreations.filter((kit) => kit.group === group) }))
    .filter(({ items }) => items.length > 0)

  return (
    <section className="workspace-empty-state" data-testid="workspace-empty-state">
      <div className="workspace-empty-state__content">
        <header className="workspace-empty-state__header">
          <KitionLogoMark alt="" aria-hidden="true" className="workspace-empty-state__logo" />
          <h1>{t('emptyState.title')}</h1>
          <p className="workspace-empty-state__description">{t('emptyState.description')}</p>
          {onOpenWelcomeGuide ? (
            <button
              type="button"
              className="workspace-empty-state__guide"
              onClick={onOpenWelcomeGuide}
              data-testid="workspace-empty-state-welcome-guide"
            >
              <BookOpen aria-hidden="true" />
              {t('emptyState.welcomeGuide')}
            </button>
          ) : null}
        </header>

        <button type="button" className="workspace-empty-state__prompt" onClick={onOpenAgent}>
          <span className="workspace-empty-state__prompt-icon" aria-hidden="true">
            <Sparkles />
          </span>
          <span className="workspace-empty-state__prompt-copy">
            <strong>{t('emptyState.prompt.title')}</strong>
            <span>{t('emptyState.prompt.description')}</span>
          </span>
          <span className="workspace-empty-state__prompt-action">
            {t('emptyState.prompt.action')}
            <ArrowRight aria-hidden="true" />
          </span>
        </button>

        {recent}

        {checklist}

        {groups.length ? (
          <div className="workspace-empty-state__create">
            <div className="workspace-empty-state__create-head">
              <h2>{t('emptyState.create.title')}</h2>
              <button type="button" className="workspace-empty-state__template" onClick={onCreateDocument}>
                <LayoutTemplate aria-hidden="true" />
                {t('emptyState.create.template')}
              </button>
            </div>
            <div className="workspace-empty-state__groups">
              {groups.map(({ group, items }) => (
                <div
                  key={group}
                  className="workspace-empty-state__group"
                  data-span={items.length >= 3 ? 'full' : 'half'}
                  role="group"
                  aria-labelledby={`workspace-empty-state-group-${group}`}
                >
                  <div id={`workspace-empty-state-group-${group}`} className="workspace-empty-state__group-label">
                    {t(`createMenu.group.${group}`)}
                  </div>
                  {items.map((kit) => (
                    <button
                      key={kit.id}
                      type="button"
                      className="workspace-empty-state__kit"
                      data-testid={`workspace-empty-state-create-${kit.id}`}
                      onClick={kit.onCreate}
                    >
                      <KitIcon kit={kit.kit} className="workspace-empty-state__kit-icon" />
                      <span className="workspace-empty-state__kit-copy">
                        <span className="workspace-empty-state__kit-name">
                          <strong>{t(kit.label)}</strong>
                          <span className="workspace-empty-state__kit-format" aria-hidden="true">.{kit.extension}</span>
                        </span>
                        <span className="workspace-empty-state__kit-summary">{t(`emptyState.kits.${kit.id}`)}</span>
                      </span>
                    </button>
                  ))}
                </div>
              ))}
            </div>
          </div>
        ) : null}

        {shortcuts}
      </div>
    </section>
  )
}
