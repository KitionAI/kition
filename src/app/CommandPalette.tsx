import { CommandIcon as Command, XIcon as X } from '@kition/tessera/icons/react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@kition/tessera/ui'
import type { ChecklistProgress } from '@/features/checklist/public'
import { useExtensionPaletteItems } from '@/features/extensions/public'
import { useAppShortcuts, useSettingsPaletteItems, type SettingsTarget } from '@/features/settings/public'
import { foldSearchText } from '@/features/settings/search/settingsIndex'
import { runHelpAction } from '@/features/support/public'
import { shortcutLabel } from '@/lib/shortcutLabel'
import { fixedAppShortcuts } from '@/services/appShortcuts'
import { recordChecklistItem } from '@/services/desktopState'
import { settingsPageShortcuts, usePaletteHelpItems, usePaletteNavigationItems } from './commandPaletteItems'

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])'

/** Runs a palette item; running any checks off the Getting Started item (kept on this computer only). */
function runItem(item: { run: () => void }) {
  void recordChecklistItem('commandPalette')
  item.run()
}

type CommandPaletteProps = {
  onClose: () => void
  onOpenSettings: (target: SettingsTarget) => void
  /** Runs a row of the Help menu (its id in `src-tauri/src/menu.rs`) as the menu does; the shell runs Getting Started's. */
  onHelpAction?: (action: string) => void
  /** The Getting Started checklist: each item still to do is a command that goes where it is done. */
  checklist?: ChecklistProgress | null
  /** New workspace: the workspace launcher, where a workspace folder is made or opened. */
  onNewWorkspace?: () => void
}

export function CommandPalette({ onClose, onOpenSettings, onHelpAction = runHelpAction, checklist = null, onNewWorkspace }: CommandPaletteProps) {
  const { t } = useTranslation('common')
  // The person's own bindings (Settings › Keyboard shortcuts), shown on the commands they run.
  const shortcuts = useAppShortcuts()
  const actions = usePaletteNavigationItems(shortcuts, onNewWorkspace)
  const helpItems = usePaletteHelpItems(checklist, onHelpAction)
  // Settings pages that have a shortcut of their own show it.
  const settingsShortcuts = settingsPageShortcuts(shortcuts)
  // Every settings page, and the rows people change most.
  const settingsItems = useSettingsPaletteItems()
  // Commands of extensions for the kit document shown now, and Run script.
  const extensionItems = useExtensionPaletteItems({ runScript: t('commandPalette.runScript'), runScriptHint: t('commandPalette.runScriptHint') })
  const [query, setQuery] = useState('')
  const allItems = useMemo(
    () => [
      ...actions.map((item) => ({ key: item.action, title: item.title, hint: item.hint, shortcut: item.shortcut, group: 'navigation', run: () => open(item.action) })),
      ...helpItems.map((item) => ({
        ...item,
        group: 'help',
        run: () => {
          onClose()
          item.run()
        },
      })),
      ...settingsItems.map((item) => ({
        key: item.key,
        title: item.title,
        hint: item.hint,
        shortcut: settingsShortcuts[item.key],
        group: 'settings',
        run: () => {
          onOpenSettings(item.target)
          onClose()
        },
      })),
      ...extensionItems.map((item) => ({
        shortcut: undefined,
        ...item,
        group: 'extensions',
        run: () => {
          onClose()
          item.run()
        },
      })),
    ],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [actions, helpItems, extensionItems, settingsItems, shortcuts.help],
  )
  // What is typed narrows the list (case and accents folded).
  const items = useMemo(() => {
    const tokens = foldSearchText(query.trim()).split(/\s+/).filter(Boolean)
    if (!tokens.length) return allItems
    return allItems.filter((item) => {
      const text = foldSearchText(`${item.title} ${item.hint}`)
      return tokens.every((token) => text.includes(token))
    })
  }, [allItems, query])
  const [cursor, setCursor] = useState(0)
  const panelRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  useEffect(() => setCursor(0), [query])
  useEffect(() => {
    panelRef.current?.querySelector<HTMLElement>('[data-testid="command-palette-row"][aria-selected="true"]')?.scrollIntoView?.({ block: 'nearest' })
  }, [cursor])

  function open(action: string) {
    if (action === 'settings') {
      onOpenSettings({ page: 'general' })
    }
    if (action === 'newWorkspace') onNewWorkspace?.()
    onClose()
  }

  useEffect(() => {
    const previouslyFocused = document.activeElement as HTMLElement | null
    const prevOverflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    inputRef.current?.focus()
    return () => {
      document.body.style.overflow = prevOverflow
      previouslyFocused?.focus?.()
    }
  }, [])

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === 'Escape') {
        event.preventDefault()
        onClose()
        return
      }
      if (event.key === 'Tab') {
        const panel = panelRef.current
        if (!panel) return
        const focusables = Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE))
        if (focusables.length === 0) return
        const first = focusables[0]
        const last = focusables[focusables.length - 1]
        const active = document.activeElement
        if (event.shiftKey) {
          if (active === first || !panel.contains(active)) {
            event.preventDefault()
            last.focus()
          }
        } else if (active === last || !panel.contains(active)) {
          event.preventDefault()
          first.focus()
        }
        return
      }
      if (event.key === 'ArrowDown') {
        event.preventDefault()
        setCursor((c) => Math.min(c + 1, items.length - 1))
        return
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault()
        setCursor((c) => Math.max(c - 1, 0))
        return
      }
      if (event.key === 'Enter') {
        event.preventDefault()
        if (items[cursor]) runItem(items[cursor])
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [items, cursor, onClose])

  return (
    <div className="command-overlay" role="presentation" onClick={onClose}>
      <div
        className="command-panel"
        data-testid="command-palette"
        role="dialog"
        aria-modal="true"
        aria-label={t('commandPalette.badge')}
        ref={panelRef}
        onClick={(event) => event.stopPropagation()}
      >
        <header className="flex items-center justify-between border-b px-4 py-2">
          <span className="inline-flex items-center gap-1.5 rounded-md bg-accent px-2 py-0.5 text-xs font-semibold uppercase tracking-wide text-accent-foreground">
            <Command className="size-3" /> {t('commandPalette.badge')}
          </span>
          <span className="text-[11px] text-muted-foreground" title={t('commandPalette.shortcuts', { palette: shortcutLabel(shortcuts.commandPalette), editor: shortcutLabel(fixedAppShortcuts.editorCommandPalette) })}>
            {shortcutLabel(shortcuts.commandPalette)} · {shortcutLabel(fixedAppShortcuts.editorCommandPalette)} · {t('commandPalette.hint')}
          </span>
        </header>
        <div className="flex items-center gap-3 border-b px-4 py-3">
          <Command className="size-4 text-muted-foreground" />
          <input
            ref={inputRef}
            className="h-9 flex-1 bg-transparent text-sm outline-none placeholder:text-muted-foreground"
            placeholder={t('commandPalette.placeholder')}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            aria-label={t('commandPalette.placeholder')}
            data-testid="command-palette-input"
          />
          <Button variant="ghost" size="md" iconOnly aria-label={t('commandPalette.close')} onClick={onClose}>
            <X className="size-4" />
          </Button>
        </div>
        <div className="max-h-[min(60vh,480px)] overflow-y-auto p-2">
          {(['navigation', 'help', 'settings', 'extensions'] as const).map((group) => {
            const rows = items.map((item, index) => ({ item, index })).filter(({ item }) => item.group === group)
            if (!rows.length) return null
            return (
              <div key={group} role="group" aria-label={t(`commandPalette.${group}`)} data-testid={`command-palette-group-${group}`}>
                <div className="px-3 pb-1 pt-2 text-[10px] font-semibold uppercase tracking-wide text-muted-foreground">
                  {t(`commandPalette.${group}`)}
                </div>
                {rows.map(({ item, index }) => (
                  <button
                    key={item.key}
                    data-testid="command-palette-row"
                    data-command={item.key}
                    aria-selected={index === cursor}
                    className={
                      'flex w-full items-center justify-between rounded-md px-3 py-3 text-left hover:bg-muted' +
                      (index === cursor ? ' bg-muted' : '')
                    }
                    onMouseEnter={() => setCursor(index)}
                    onClick={() => runItem(item)}
                  >
                    <span>
                      <strong className="block text-sm">{item.title}</strong>
                      <small className="text-muted-foreground">{item.hint}</small>
                    </span>
                    {item.shortcut ? <kbd className="text-xs text-muted-foreground">{item.shortcut}</kbd> : null}
                  </button>
                ))}
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
