import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'

import { openSettings, useAppShortcuts } from '@/features/settings/public'
import { shortcutLabel } from '@/lib/shortcutLabel'
import type { AppShortcutId } from '@/services/appShortcuts'

/** The three shortcuts the workspace's home teaches. */
const HINTS: readonly AppShortcutId[] = ['commandPalette', 'newDocument', 'openWorkspace']

/**
 * Three shortcuts on the workspace's home, with the keys the person has now (Settings › Keyboard
 * shortcuts, where the link goes), as their platform writes them.
 */
export function WorkspaceShortcutHints() {
  const { t } = useTranslation('workspace')
  const { t: tSettings } = useTranslation('settings')
  const shortcuts = useAppShortcuts()
  return (
    <section className="workspace-empty-state__shortcuts" aria-labelledby="workspace-empty-state-shortcuts" data-testid="workspace-shortcut-hints">
      <h2 id="workspace-empty-state-shortcuts" className="sr-only">{t('emptyState.shortcuts.title')}</h2>
      <dl>
        {HINTS.map((id) => (
          <div key={id} data-shortcut={id}>
            <dt>{tSettings(`shortcuts.items.${id}.title`)}</dt>
            <dd><kbd>{shortcutLabel(shortcuts[id])}</kbd></dd>
          </div>
        ))}
      </dl>
      <Button variant="link" size="2xs" className="workspace-empty-state__shortcuts-change" onClick={() => openSettings({ page: 'shortcuts' })}>
        {t('emptyState.shortcuts.change')}
      </Button>
    </section>
  )
}
