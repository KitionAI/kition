import { useEffect, useState } from 'react'
import { Button } from '@kition/tessera/ui'
import { shortcutLabel } from '@/lib/shortcutLabel'
import { shortcutFromEvent } from '@/lib/shortcuts'
import {
  appShortcutDefaults,
  fixedAppShortcuts,
  resolveAppShortcuts,
  shortcutProblem,
  type AppShortcutId,
  type FixedAppShortcutId,
  type ShortcutProblem,
} from '@/services/appShortcuts'
import { useTranslation } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { useSettingsStore, type SettingsStore } from '@/features/settings/ui/useSettingsStore'

type Recorder = {
  /** The shortcut waiting for its new keys, if any. */
  recording: AppShortcutId | null
  setRecording: (id: AppShortcutId | null) => void
  /** Why the keys pressed for a shortcut were not taken. */
  problems: Partial<Record<AppShortcutId, string>>
}

/**
 * Settings › Keyboard shortcuts: every shortcut of Kition. Change one by pressing its new keys;
 * keys another shortcut has, or that the system or text editing owns, are refused on the row.
 * A change applies at once, everywhere outside a document editor.
 */
export function ShortcutsSettings() {
  const { t } = useTranslation('settings')
  const store = useSettingsStore()
  const current = resolveAppShortcuts(store.settings.shortcuts)
  const [recording, setRecording] = useState<AppShortcutId | null>(null)
  const [problems, setProblems] = useState<Partial<Record<AppShortcutId, string>>>({})

  function problemText(problem: ShortcutProblem, combo: string) {
    const keys = shortcutLabel(combo)
    if (problem.kind === 'needsModifier') return t('shortcuts.needsModifier', { keys })
    if (problem.kind === 'reserved') return t('shortcuts.reserved', { keys })
    return t('shortcuts.conflict', { keys, name: t(`shortcuts.items.${problem.with}.title`) })
  }

  // While a row waits for keys, every key goes to it: no other shortcut fires, Esc cancels and Tab moves on.
  useEffect(() => {
    if (!recording) return
    const id = recording
    function onKeyDown(event: KeyboardEvent) {
      const plain = !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey
      if (event.key === 'Tab' && !event.metaKey && !event.ctrlKey && !event.altKey) {
        setRecording(null)
        return
      }
      event.preventDefault()
      event.stopImmediatePropagation()
      if (plain && event.key === 'Escape') {
        setRecording(null)
        return
      }
      const combo = shortcutFromEvent(event)
      if (!combo) return
      setRecording(null)
      const problem = shortcutProblem(id, combo, current)
      setProblems((shown) => ({ ...shown, [id]: problem ? problemText(problem, combo) : undefined }))
      if (!problem) bind(store, id, combo)
    }
    window.addEventListener('keydown', onKeyDown, true)
    return () => window.removeEventListener('keydown', onKeyDown, true)
  })

  const recorder: Recorder = {
    recording,
    setRecording: (id) => {
      if (id) setProblems((shown) => ({ ...shown, [id]: undefined }))
      setRecording(id)
    },
    problems,
  }

  return (
    <SettingsPage title={t('shortcuts.paneTitle')} description={t('shortcuts.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup title={t('shortcuts.changeableSection')} description={t('shortcuts.changeableSectionDescription')}>
        <ShortcutRow settingKey="shortcuts.commandPalette" store={store} recorder={recorder} />
        <ShortcutRow settingKey="shortcuts.newDocument" store={store} recorder={recorder} />
        <ShortcutRow settingKey="shortcuts.openWorkspace" store={store} recorder={recorder} />
        <ShortcutRow settingKey="shortcuts.closeTab" store={store} recorder={recorder} />
        <ShortcutRow settingKey="shortcuts.help" store={store} recorder={recorder} />
        <ShortcutRow settingKey="shortcuts.toggleFullscreen" store={store} recorder={recorder} />
        <ShortcutRow settingKey="shortcuts.reloadWindow" store={store} recorder={recorder} />
      </SettingsGroup>
      <SettingsGroup title={t('shortcuts.fixedSection')} description={t('shortcuts.fixedSectionDescription')}>
        {(Object.keys(fixedAppShortcuts) as FixedAppShortcutId[]).map((id) => (
          <SettingsRow
            key={id}
            kind="shortcut"
            title={t(`shortcuts.items.${id}.title`)}
            description={t(`shortcuts.items.${id}.description`)}
          >
            <kbd className="settings-shortcut-keys">{shortcutLabel(fixedAppShortcuts[id])}</kbd>
          </SettingsRow>
        ))}
      </SettingsGroup>
    </SettingsPage>
  )
}

/** Saves `combo` as the shortcut of `id`; the default is stored as no change at all. */
function bind(store: SettingsStore, id: AppShortcutId, combo: string | null) {
  store.apply(`shortcuts.${id}`, (current) => {
    const shortcuts = { ...current.shortcuts }
    if (combo === null || combo === appShortcutDefaults[id]) delete shortcuts[id]
    else shortcuts[id] = combo
    return { ...current, shortcuts }
  })
}

type ShortcutRowProps = {
  settingKey: `shortcuts.${AppShortcutId}`
  store: SettingsStore
  recorder: Recorder
}

/** One shortcut: its keys, Change (then the new keys), and Reset to its default. */
function ShortcutRow({ settingKey, store, recorder }: ShortcutRowProps) {
  const { t } = useTranslation('settings')
  const id = settingKey.slice('shortcuts.'.length) as AppShortcutId
  const combo = resolveAppShortcuts(store.settings.shortcuts)[id]
  const title = t(`shortcuts.items.${id}.title`)
  const recording = recorder.recording === id
  return (
    <SettingsRow
      settingKey={settingKey}
      kind="shortcut"
      title={title}
      description={t(`shortcuts.items.${id}.description`)}
      note={combo === appShortcutDefaults[id] ? undefined : t('row.default', { value: shortcutLabel(appShortcutDefaults[id]) })}
      error={recorder.problems[id] ?? store.errorOf(settingKey)}
      onReset={combo === appShortcutDefaults[id] ? undefined : () => bind(store, id, null)}
    >
      <kbd className="settings-shortcut-keys" data-testid={`shortcut-keys-${id}`}>{shortcutLabel(combo)}</kbd>
      <Button
        size="md"
        variant={recording ? 'primary' : 'secondary'}
        aria-pressed={recording}
        aria-label={recording ? t('shortcuts.recordingLabel', { name: title }) : t('shortcuts.changeLabel', { name: title })}
        onClick={() => recorder.setRecording(recording ? null : id)}
        onBlur={() => {
          if (recording) recorder.setRecording(null)
        }}
        data-testid={`shortcut-change-${id}`}
      >
        {recording ? t('shortcuts.recording') : t('shortcuts.change')}
      </Button>
    </SettingsRow>
  )
}
