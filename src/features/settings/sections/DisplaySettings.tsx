import { useEffect, useRef, useState } from 'react'
import { applyDesktopAppearance, applyDesktopDisplay, createDefaultDesktopDisplaySettings, createDefaultDesktopSettings, loadDesktopSettings, saveDesktopSettings } from '@/services/desktopSettings'
import type { DesktopDisplaySettings, DesktopSettingsState, DesktopThemeMode } from '@/types/desktopSettings'
import { cn } from '@/lib/cn'
import { Button, Select, TextInput } from '@kition/tessera/ui'
import { SettingsPaneHeader, SettingsSection, SettingsRow, SettingsActionBar } from '@/features/settings/primitives'
import { useTranslation } from '@/i18n'
import { RotateCcwIcon as RotateCcw } from '@kition/tessera/icons/react'

const themeModeOptions: Array<{ value: DesktopThemeMode }> = [
  { value: 'light' },
  { value: 'dark' },
  { value: 'auto' },
]

const displayDensityOptions: Array<{ value: DesktopDisplaySettings['density'] }> = [
  { value: 'compact' },
  { value: 'normal' },
  { value: 'relaxed' },
]

const displayLineHeightOptions: Array<{ value: DesktopDisplaySettings['agentTimelineLineHeight'] }> = [
  { value: 'tight' },
  { value: 'normal' },
  { value: 'loose' },
]

const displayCodeFontOptions: Array<{ label: string; value: DesktopDisplaySettings['codeFontFamily'] }> = [
  { label: 'JetBrains Mono', value: 'JetBrains Mono' },
  { label: 'Fira Code', value: 'Fira Code' },
  { label: 'Menlo', value: 'Menlo' },
  { label: 'Consolas', value: 'Consolas' },
  { label: '', value: 'system-ui' },
]

type UpdateDisplay = <Field extends keyof DesktopDisplaySettings>(field: Field, value: DesktopDisplaySettings[Field]) => void

type DisplaySectionProps = {
  display: DesktopDisplaySettings
  theme: DesktopThemeMode
  onUpdate: UpdateDisplay
  onUpdateTheme: (value: DesktopThemeMode) => void
}

/** How long a slider or a typed number waits for the next change before it is saved (ms). */
export const DISPLAY_SAVE_DELAY_MS = 400

/** The fields that change continuously (a slider, a typed number): their saves wait for the last change. */
const continuousFields = new Set<keyof DesktopDisplaySettings>(['zoomLevel', 'codeFontSize'])

/**
 * The Display pane. Every change applies at once and is saved at once (a slider or a typed number
 * after it settles): there is no Save button, which at the bottom of the dialog is easy to miss.
 * Saves run one after another and each saves the pane's latest state, so the last change wins.
 */
export function DisplaySettings() {
  const { t } = useTranslation('settings')
  const [settings, setSettings] = useState<DesktopSettingsState>(createDefaultDesktopSettings())
  const [feedback, setFeedback] = useState('')
  const [loading, setLoading] = useState(true)
  const [lastSavedAt, setLastSavedAt] = useState<number | null>(null)
  const latest = useRef(settings)
  const mounted = useRef(true)
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const saves = useRef<Promise<void>>(Promise.resolve())

  useEffect(() => {
    mounted.current = true
    loadDesktopSettings()
      .then((value) => {
        if (mounted.current) {
          latest.current = value
          setSettings(value)
        }
      })
      .finally(() => {
        if (mounted.current) {
          setLoading(false)
        }
      })
    return () => {
      mounted.current = false
      // A change still waiting for its save is saved as the pane closes.
      if (timer.current !== null) {
        clearTimeout(timer.current)
        timer.current = null
        saveLatest()
      }
    }
  }, [])

  /** Queues a save of the pane's latest state (after the saves already running). */
  function saveLatest(feedbackOnDone?: string) {
    saves.current = saves.current.then(async () => {
      try {
        await saveDesktopSettings(latest.current)
        if (mounted.current) {
          setFeedback(feedbackOnDone ?? '')
          setLastSavedAt(Date.now())
        }
      } catch (error: any) {
        if (mounted.current) {
          setFeedback(error?.message || t('display.saveFailed'))
        }
      }
    })
  }

  /** Shows `next` and saves it: at once, or after `delay` ms without another change. */
  function commit(next: DesktopSettingsState, delay = 0) {
    latest.current = next
    setSettings(next)
    if (timer.current !== null) {
      clearTimeout(timer.current)
      timer.current = null
    }
    if (delay > 0) {
      timer.current = setTimeout(() => {
        timer.current = null
        saveLatest()
      }, delay)
    } else {
      saveLatest()
    }
  }

  function updateDisplay<Field extends keyof DesktopDisplaySettings>(
    field: Field,
    value: DesktopDisplaySettings[Field],
  ) {
    const next = { ...latest.current, display: { ...latest.current.display, [field]: value } }
    applyDesktopDisplay(next.display)
    commit(next, continuousFields.has(field) ? DISPLAY_SAVE_DELAY_MS : 0)
  }

  function updateTheme(value: DesktopThemeMode) {
    const next = { ...latest.current, general: { ...latest.current.general, theme: value } }
    applyDesktopAppearance(value)
    commit(next)
  }

  function resetToDefaults() {
    const defaults = createDefaultDesktopDisplaySettings()
    applyDesktopDisplay(defaults)
    latest.current = { ...latest.current, display: defaults }
    setSettings(latest.current)
    if (timer.current !== null) {
      clearTimeout(timer.current)
      timer.current = null
    }
    saveLatest(t('display.restored'))
  }

  if (loading) {
    return (
      <div className="settings-pane">
        <SettingsPaneHeader title={t('display.paneTitle')} description={t('display.paneDescription')} />
        <div className="settings-pane-loading">{t('display.loading')}</div>
      </div>
    )
  }

  const display = settings.display

  return (
    <div className="settings-pane">
      <SettingsPaneHeader title={t('display.paneTitle')} description={t('display.paneDescription')} />
      <DisplayAppearanceSection display={display} theme={settings.general.theme} onUpdate={updateDisplay} onUpdateTheme={updateTheme} />
      <DisplayTypographySection display={display} theme={settings.general.theme} onUpdate={updateDisplay} onUpdateTheme={updateTheme} />
      {feedback ? <div className="settings-feedback">{feedback}</div> : null}
      <SettingsActionBar
        dirty={false}
        onSave={() => undefined}
        onCancel={() => undefined}
        lastSavedAt={lastSavedAt}
        destructive={
          <Button variant="secondary" size="sm" onClick={resetToDefaults}>
            <RotateCcw className="size-4" />
            {t('display.restoreDefaults')}
          </Button>
        }
      />
    </div>
  )
}

function DisplayAppearanceSection({ display, theme, onUpdate, onUpdateTheme }: DisplaySectionProps) {
  const { t } = useTranslation('settings')
  return (
    <SettingsSection title={t('display.appearanceSection')}>
      <SettingsRow
        title={t('display.theme')}
        description={t('display.themeDescription')}
      >
        <div className="settings-toggle-group">
          {themeModeOptions.map((item) => (
            <Button
              key={item.value}
              size="sm"
              variant={theme === item.value ? 'primary' : 'secondary'}
              onClick={() => onUpdateTheme(item.value)}
            >
              {t(`themeMode.${item.value}`)}
            </Button>
          ))}
        </div>
      </SettingsRow>
      <SettingsRow
        title={t('display.uiZoom')}
        description={t('display.uiZoomDescription', { percent: Math.round(display.zoomLevel * 100) })}
      >
        <input
          type="range"
          min={0.85}
          max={1.5}
          step={0.05}
          value={display.zoomLevel}
          aria-label={t('display.uiZoom')}
          onChange={(event) => onUpdate('zoomLevel', Number(event.target.value))}
          className="w-full max-w-[220px]"
        />
      </SettingsRow>
      <SettingsRow
        title={t('display.uiDensity')}
        description={t('display.uiDensityDescription')}
      >
        <div className="settings-toggle-group">
          {displayDensityOptions.map((item) => (
            <Button
              key={item.value}
              size="sm"
              variant={display.density === item.value ? 'primary' : 'secondary'}
              onClick={() => onUpdate('density', item.value)}
            >
              {t(`display.density.${item.value}`)}
            </Button>
          ))}
        </div>
      </SettingsRow>
      <SettingsRow
        title={t('display.reduceMotion')}
        description={t('display.reduceMotionDescription')}
      >
        <span className={cn('el-switch', display.reduceMotion && 'is-checked')}>
          <button
            type="button"
            role="switch"
            aria-checked={display.reduceMotion}
            className="settings-switch-button"
            aria-label={t('display.reduceMotion')}
            onClick={() => onUpdate('reduceMotion', !display.reduceMotion)}
          />
        </span>
      </SettingsRow>
      <SettingsRow
        title={t('display.showDocumentToolbar')}
        description={t('display.showDocumentToolbarDescription')}
      >
        <span className={cn('el-switch', display.showDocumentToolbar && 'is-checked')}>
          <button
            type="button"
            role="switch"
            aria-checked={display.showDocumentToolbar}
            className="settings-switch-button"
            aria-label={t('display.showDocumentToolbar')}
            onClick={() => onUpdate('showDocumentToolbar', !display.showDocumentToolbar)}
          />
        </span>
      </SettingsRow>
    </SettingsSection>
  )
}

function DisplayTypographySection({ display, theme, onUpdate, onUpdateTheme }: DisplaySectionProps) {
  const { t } = useTranslation('settings')
  return (
    <SettingsSection title={t('display.typographySection')}>
      <SettingsRow title={t('display.codeFont')}>
        <Select size="lg"
          className="settings-select w-full max-w-[220px]"
          value={display.codeFontFamily}
          onChange={(event) => onUpdate('codeFontFamily', event.target.value as DesktopDisplaySettings['codeFontFamily'])}
        >
          {displayCodeFontOptions.map((option) => (
            <option key={option.value} value={option.value}>
              {option.value === 'system-ui' ? t('display.codeFontSystem') : option.label}
            </option>
          ))}
        </Select>
      </SettingsRow>
      <SettingsRow
        title={t('display.codeFontSize')}
        description={t('display.codeFontSizeDescription')}
      >
        <TextInput size="lg"
          type="number"
          min={12}
          max={18}
          step={1}
          value={display.codeFontSize}
          onChange={(event) => onUpdate('codeFontSize', Number(event.target.value))}
          className="settings-input w-full max-w-[120px]"
          aria-label={t('display.codeFontSize')}
        />
      </SettingsRow>
      <SettingsRow title={t('display.agentTimelineLineHeight')}>
        <div className="settings-toggle-group">
          {displayLineHeightOptions.map((item) => (
            <Button
              key={item.value}
              size="sm"
              variant={display.agentTimelineLineHeight === item.value ? 'primary' : 'secondary'}
              onClick={() => onUpdate('agentTimelineLineHeight', item.value)}
            >
              {t(`display.lineHeight.${item.value}`)}
            </Button>
          ))}
        </div>
      </SettingsRow>
    </SettingsSection>
  )
}
