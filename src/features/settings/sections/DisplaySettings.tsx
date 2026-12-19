import { RotateCcwIcon as RotateCcw } from '@kition/tessera/icons/react'
import { Button, Slider } from '@kition/tessera/ui'
import { applyDesktopAppearance, applyDesktopDisplay, createDefaultDesktopDisplaySettings, createDefaultDesktopSettings } from '@/services/desktopSettings'
import type { DesktopDisplaySettings, DesktopSettingsState, DesktopThemeMode } from '@/types/desktopSettings'
import { useTranslation } from '@/i18n'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { NumberRow, SegmentedRow, SelectRow, SwitchRow } from '@/features/settings/ui/rows'
import { useSettingsStore } from '@/features/settings/ui/useSettingsStore'

const displayDefaults = createDefaultDesktopDisplaySettings()
const themeDefault = createDefaultDesktopSettings().general.theme

const codeFonts: ReadonlyArray<DesktopDisplaySettings['codeFontFamily']> = ['JetBrains Mono', 'Fira Code', 'Menlo', 'Consolas', 'system-ui']

/** How long a slider waits for the next change before it is saved (ms). */
export const DISPLAY_SAVE_DELAY_MS = 400

const applyDisplay = (state: DesktopSettingsState) => applyDesktopDisplay(state.display)

/** Settings › Appearance: theme, zoom, density, motion and type. Every change applies and is saved at once. */
export function DisplaySettings() {
  const { t } = useTranslation('settings')
  const store = useSettingsStore()
  const display = store.settings.display
  const theme = store.settings.general.theme

  if (store.loading) {
    return (
      <SettingsPage title={t('display.paneTitle')} description={t('display.paneDescription')}>
        <div className="settings-pane-loading">{t('display.loading')}</div>
      </SettingsPage>
    )
  }

  function setDisplay<Field extends keyof DesktopDisplaySettings>(field: Field, value: DesktopDisplaySettings[Field], delay = 0) {
    store.apply(`display.${field}`, (current) => ({ ...current, display: { ...current.display, [field]: value } }), {
      delay,
      effect: applyDisplay,
    })
  }

  function setTheme(value: DesktopThemeMode) {
    store.apply('general.theme', (current) => ({ ...current, general: { ...current.general, theme: value } }), {
      effect: (state) => applyDesktopAppearance(state.general.theme),
    })
  }

  function restoreDefaults() {
    store.apply('display.zoomLevel', (current) => ({ ...current, display: createDefaultDesktopDisplaySettings() }), { effect: applyDisplay })
  }

  const zoomPercent = Math.round(display.zoomLevel * 100)

  return (
    <SettingsPage title={t('display.paneTitle')} description={t('display.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup title={t('display.appearanceSection')}>
        <SegmentedRow<DesktopThemeMode>
          settingKey="general.theme"
          title={t('display.theme')}
          description={t('display.themeDescription')}
          value={theme}
          segments={(['light', 'dark', 'auto'] as const).map((value) => ({ value, label: t(`themeMode.${value}`) }))}
          onChange={setTheme}
          defaultValue={themeDefault}
          error={store.errorOf('general.theme')}
        />
        <SettingsRow
          settingKey="display.zoomLevel"
          kind="slider"
          title={t('display.uiZoom')}
          description={t('display.uiZoomDescription', { percent: zoomPercent })}
          note={t('row.default', { value: `${Math.round(displayDefaults.zoomLevel * 100)}%` })}
          error={store.errorOf('display.zoomLevel')}
          onReset={display.zoomLevel === displayDefaults.zoomLevel ? undefined : () => setDisplay('zoomLevel', displayDefaults.zoomLevel)}
        >
          <Slider
            className="settings-slider"
            min={0.85}
            max={1.5}
            step={0.05}
            value={display.zoomLevel}
            label={t('display.uiZoom')}
            onChange={(value) => setDisplay('zoomLevel', value, DISPLAY_SAVE_DELAY_MS)}
          />
        </SettingsRow>
        <SegmentedRow<DesktopDisplaySettings['density']>
          settingKey="display.density"
          title={t('display.uiDensity')}
          description={t('display.uiDensityDescription')}
          value={display.density}
          segments={(['compact', 'normal', 'relaxed'] as const).map((value) => ({ value, label: t(`display.density.${value}`) }))}
          onChange={(value) => setDisplay('density', value)}
          defaultValue={displayDefaults.density}
          error={store.errorOf('display.density')}
        />
        <SwitchRow
          settingKey="display.reduceMotion"
          title={t('display.reduceMotion')}
          description={t('display.reduceMotionDescription')}
          checked={display.reduceMotion}
          onCheckedChange={(checked) => setDisplay('reduceMotion', checked)}
          defaultChecked={displayDefaults.reduceMotion}
          error={store.errorOf('display.reduceMotion')}
        />
        <SwitchRow
          settingKey="display.showDocumentToolbar"
          title={t('display.showDocumentToolbar')}
          description={t('display.showDocumentToolbarDescription')}
          checked={display.showDocumentToolbar}
          onCheckedChange={(checked) => setDisplay('showDocumentToolbar', checked)}
          defaultChecked={displayDefaults.showDocumentToolbar}
          error={store.errorOf('display.showDocumentToolbar')}
        />
      </SettingsGroup>
      <SettingsGroup title={t('display.typographySection')}>
        <SelectRow<DesktopDisplaySettings['codeFontFamily']>
          settingKey="display.codeFontFamily"
          title={t('display.codeFont')}
          value={display.codeFontFamily}
          options={codeFonts.map((value) => ({ value, label: value === 'system-ui' ? t('display.codeFontSystem') : value }))}
          onChange={(value) => setDisplay('codeFontFamily', value)}
          defaultValue={displayDefaults.codeFontFamily}
          error={store.errorOf('display.codeFontFamily')}
        />
        <NumberRow
          settingKey="display.codeFontSize"
          title={t('display.codeFontSize')}
          description={t('display.codeFontSizeDescription')}
          value={display.codeFontSize}
          min={12}
          max={18}
          defaultValue={displayDefaults.codeFontSize}
          unit="px"
          onCommit={(value) => setDisplay('codeFontSize', value)}
          error={store.errorOf('display.codeFontSize')}
        />
        <SegmentedRow<DesktopDisplaySettings['agentTimelineLineHeight']>
          settingKey="display.agentTimelineLineHeight"
          title={t('display.agentTimelineLineHeight')}
          value={display.agentTimelineLineHeight}
          segments={(['tight', 'normal', 'loose'] as const).map((value) => ({ value, label: t(`display.lineHeight.${value}`) }))}
          onChange={(value) => setDisplay('agentTimelineLineHeight', value)}
          defaultValue={displayDefaults.agentTimelineLineHeight}
          error={store.errorOf('display.agentTimelineLineHeight')}
        />
      </SettingsGroup>
      <div className="settings-page-actions">
        <Button variant="secondary" size="sm" onClick={restoreDefaults}>
          <RotateCcw className="size-4" />
          {t('display.restoreDefaults')}
        </Button>
      </div>
    </SettingsPage>
  )
}
