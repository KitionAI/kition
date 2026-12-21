import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { useGoToChecklistItem, type ChecklistProgress } from '@/features/checklist/public'
import { shortcutLabel } from '@/lib/shortcutLabel'
import { fixedAppShortcuts, type AppShortcutId } from '@/services/appShortcuts'

/** A shortcut as the person's platform writes it; none for a combo that is not set. */
const keys = (combo: string | undefined) => (combo ? shortcutLabel(combo) : undefined)

type Shortcuts = Partial<Record<AppShortcutId, string>>

/**
 * The command palette's Navigation group: back to the workspace, Settings (⌘,) and, where the
 * window has it, New workspace with the person's Open workspace keys.
 */
export function usePaletteNavigationItems(shortcuts: Shortcuts, onNewWorkspace: (() => void) | undefined) {
  const { t } = useTranslation('common')
  return useMemo(() => [
    { action: 'workspace', title: t('commandPalette.backToWorkspace'), hint: t('commandPalette.backToWorkspaceHint'), shortcut: undefined },
    { action: 'settings', title: t('commandPalette.openSettings'), hint: t('commandPalette.openSettingsHint'), shortcut: keys(fixedAppShortcuts.openSettings) },
    ...(onNewWorkspace
      ? [{ action: 'newWorkspace', title: t('commandPalette.newWorkspace'), hint: t('commandPalette.newWorkspaceHint'), shortcut: keys(shortcuts.openWorkspace) }]
      : []),
  ], [t, onNewWorkspace, shortcuts.openWorkspace])
}

/** The keys of the settings pages that have a shortcut of their own (`settings.<page>`). */
export function settingsPageShortcuts(shortcuts: Shortcuts): Record<string, string | undefined> {
  return {
    'settings.general': keys(fixedAppShortcuts.openSettings),
    'settings.help': keys(shortcuts.help),
  }
}

type HelpPaletteItem = { key: string; title: string; hint: string; shortcut: undefined; run: () => void }

/**
 * The command palette's Help group: every row of the Help menu (where Windows and Linux, which have
 * no menu bar, find them), run as the menu runs them (`onHelpAction`, the row's id in
 * `src-tauri/src/menu.rs`), then each Getting Started item still to do. The palette's own item is
 * left out: running any command checks it off.
 */
export function usePaletteHelpItems(
  checklist: ChecklistProgress | null,
  onHelpAction: (action: string) => void,
): HelpPaletteItem[] {
  const { t } = useTranslation('common')
  const { t: tWorkspace } = useTranslation('workspace')
  const goToChecklistItem = useGoToChecklistItem()
  return useMemo(() => {
    const item = (key: string, title: string, hint: string): HelpPaletteItem =>
      ({ key, title, hint, shortcut: undefined, run: () => onHelpAction(key) })
    const command = (key: string, name: string) => item(key, t(`commandPalette.${name}`), t(`commandPalette.${name}Hint`))
    // The menu's own words for the community rows and Getting Started.
    const row = (key: string, label: string, hint: string) => item(key, tWorkspace(label), t(`commandPalette.${hint}`))
    return [
      command('help.sendFeedback', 'sendFeedback'),
      command('help.keyboardShortcuts', 'keyboardShortcuts'),
      command('help.checkForUpdates', 'checkForUpdates'),
      command('help.documentation', 'documentation'),
      command('help.changelog', 'changelog'),
      row('community:discord', 'community.discord', 'discordHint'),
      row('community:reddit', 'community.reddit', 'redditHint'),
      // TODO(star prompt, #93): Star also completes the star prompt there, as the menu row does.
      row('community:github', 'community.github', 'githubHint'),
      row('community:sponsor', 'community.sponsor', 'sponsorHint'),
      row('help.gettingStarted', 'checklist.menu.gettingStarted', 'gettingStartedHint'),
      row('help.reopenOnboarding', 'checklist.menu.reopenOnboarding', 'reopenOnboardingHint'),
      ...(checklist?.remaining ?? []).filter((each) => each.id !== 'commandPalette').map((each) => ({
        key: `help.gettingStarted.${each.id}`,
        title: t('commandPalette.checklistItem', { name: tWorkspace(`checklist.items.${each.id}.title`) }),
        hint: tWorkspace(`checklist.items.${each.id}.description`),
        shortcut: undefined,
        run: () => goToChecklistItem(each.id),
      })),
    ]
  }, [t, tWorkspace, checklist, onHelpAction, goToChecklistItem])
}
