import { useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { useGoToChecklistItem, type ChecklistProgress } from '@/features/checklist/public'
import type { SettingsTarget } from '@/features/settings/public'
import { openFeedbackDialog, runHelpAction } from '@/features/support/public'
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
 * The command palette's Help group: the Help menu's commands (where Windows and Linux, which have no
 * menu bar, find them), then each Getting Started item still to do. The palette's own item is left
 * out: running any command checks it off.
 */
export function usePaletteHelpItems(
  checklist: ChecklistProgress | null,
  onOpenSettings: (target: SettingsTarget) => void,
): HelpPaletteItem[] {
  const { t } = useTranslation('common')
  const { t: tWorkspace } = useTranslation('workspace')
  const goToChecklistItem = useGoToChecklistItem()
  return useMemo(() => {
    const item = (key: string, name: string, run: () => void): HelpPaletteItem =>
      ({ key, title: t(`commandPalette.${name}`), hint: t(`commandPalette.${name}Hint`), shortcut: undefined, run })
    return [
      item('help.sendFeedback', 'sendFeedback', openFeedbackDialog),
      item('help.keyboardShortcuts', 'keyboardShortcuts', () => onOpenSettings({ page: 'shortcuts' })),
      item('help.checkForUpdates', 'checkForUpdates', () => runHelpAction('help.checkForUpdates')),
      item('help.documentation', 'documentation', () => runHelpAction('help.documentation')),
      item('help.changelog', 'changelog', () => runHelpAction('help.changelog')),
      ...(checklist?.remaining ?? []).filter((each) => each.id !== 'commandPalette').map((each) => ({
        key: `help.gettingStarted.${each.id}`,
        title: t('commandPalette.checklistItem', { name: tWorkspace(`checklist.items.${each.id}.title`) }),
        hint: tWorkspace(`checklist.items.${each.id}.description`),
        shortcut: undefined,
        run: () => goToChecklistItem(each.id),
      })),
    ]
  }, [t, tWorkspace, checklist, onOpenSettings, goToChecklistItem])
}
