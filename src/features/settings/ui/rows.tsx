import { useEffect, useState, type ReactNode } from 'react'
import { ChevronRightIcon as ChevronRight } from '@kition/tessera/icons/react'
import { Button, Segmented, Select, Switch, TextInput } from '@kition/tessera/ui'
import { isPristine } from '@/features/settings/dirty'
import { useTranslation } from '@/i18n'
import { SettingsRow, type SettingsRowProps } from './SettingsRow'

type RowBase = Omit<SettingsRowProps, 'children' | 'onReset' | 'controlId' | 'kind'> & {
  testId?: string
}

/** Offers "Reset to default" only while `value` differs from a known default. */
function resetTo<V>(value: V, defaultValue: V | undefined, onChange: (value: V) => void) {
  if (defaultValue === undefined || isPristine(value, defaultValue)) return undefined
  return () => onChange(defaultValue)
}

type SwitchRowProps = RowBase & {
  checked: boolean
  onCheckedChange: (checked: boolean) => void
  defaultChecked?: boolean
}

/** An on/off setting that applies at once. */
export function SwitchRow({ checked, onCheckedChange, defaultChecked, testId, ...row }: SwitchRowProps) {
  return (
    <SettingsRow {...row} kind="switch" onReset={resetTo(checked, defaultChecked, onCheckedChange)}>
      <Switch
        checked={checked}
        onCheckedChange={onCheckedChange}
        aria-label={row.title}
        disabled={Boolean(row.disabledReason)}
        data-testid={testId}
      />
    </SettingsRow>
  )
}

type RowOption<V extends string> = { value: V; label: string }

type SelectRowProps<V extends string> = RowBase & {
  value: V
  options: readonly RowOption<V>[]
  onChange: (value: V) => void
  defaultValue?: V
}

/** One choice from a list (a drop-down). */
export function SelectRow<V extends string>({ value, options, onChange, defaultValue, testId, ...row }: SelectRowProps<V>) {
  return (
    <SettingsRow {...row} kind="select" onReset={resetTo(value, defaultValue, onChange)}>
      <Select
        size="lg"
        className="settings-select"
        value={value}
        onChange={(event) => onChange(event.target.value as V)}
        aria-label={row.title}
        disabled={Boolean(row.disabledReason)}
        data-testid={testId}
      >
        {options.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
      </Select>
    </SettingsRow>
  )
}

type SegmentedRowProps<V extends string> = RowBase & {
  value: V
  segments: readonly RowOption<V>[]
  onChange: (value: V) => void
  defaultValue?: V
  /** Shown under the control (the theme's preview). */
  after?: ReactNode
}

/** One choice from two to four, all in view. */
export function SegmentedRow<V extends string>({ value, segments, onChange, defaultValue, testId, after, ...row }: SegmentedRowProps<V>) {
  return (
    <SettingsRow {...row} kind="segmented" onReset={resetTo(value, defaultValue, onChange)}>
      <div className="settings-segmented">
        <Segmented
          label={row.title}
          value={value}
          segments={segments}
          onChange={onChange}
          size="sm"
          disabled={Boolean(row.disabledReason)}
          groupTestId={testId}
        />
        {after}
      </div>
    </SettingsRow>
  )
}

type NumberRowProps = RowBase & {
  value: number
  min: number
  max: number
  step?: number
  defaultValue: number
  /** A unit after the number in the note ("px"). */
  unit?: string
  onCommit: (value: number) => void
}

/**
 * A number typed in a field: it commits on blur or Enter, and a number out of range (or no number)
 * puts the field back to the value it had. The note says the default.
 */
export function NumberRow({ value, min, max, step = 1, defaultValue, unit, onCommit, testId, ...row }: NumberRowProps) {
  const { t } = useTranslation('settings')
  const [draft, setDraft] = useState(String(value))
  useEffect(() => setDraft(String(value)), [value])

  function commit() {
    const next = Number(draft.trim())
    if (draft.trim() === '' || !Number.isFinite(next) || next < min || next > max) {
      setDraft(String(value))
      return
    }
    if (next !== value) onCommit(next)
  }

  return (
    <SettingsRow
      {...row}
      kind="number"
      note={row.note ?? t('row.default', { value: unit ? `${defaultValue} ${unit}` : String(defaultValue) })}
      onReset={resetTo(value, defaultValue, onCommit)}
    >
      <TextInput
        size="lg"
        type="number"
        inputMode="numeric"
        min={min}
        max={max}
        step={step}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === 'Enter') commit()
          if (event.key === 'Escape' && draft !== String(value)) {
            event.stopPropagation()
            setDraft(String(value))
          }
        }}
        className="settings-input settings-input--number"
        aria-label={row.title}
        disabled={Boolean(row.disabledReason)}
        data-testid={testId}
      />
    </SettingsRow>
  )
}

type TextRowProps = RowBase & {
  value: string
  onCommit: (value: string) => void
  placeholder?: string
  /** A message when `value` cannot be committed; the field keeps the text so it can be fixed. */
  validate?: (value: string) => string | undefined
  inputMode?: 'text' | 'url' | 'numeric'
  /** The text as typed, before it commits (`undefined` once it has, or was put back). */
  onDraftChange?: (draft: string | undefined) => void
}

/** A short text (an address, a list of hosts): it commits on blur or Enter; Escape puts it back. */
export function TextRow({ value, onCommit, placeholder, validate, inputMode = 'text', onDraftChange, testId, ...row }: TextRowProps) {
  const [draft, setDraftState] = useState(value)
  const [invalid, setInvalid] = useState<string | undefined>(undefined)

  function setDraft(next: string) {
    setDraftState(next)
    onDraftChange?.(next === value ? undefined : next)
  }

  useEffect(() => {
    setDraftState(value)
    setInvalid(undefined)
  }, [value])

  function commit() {
    if (draft === value) {
      setInvalid(undefined)
      return
    }
    const problem = validate?.(draft)
    setInvalid(problem)
    if (!problem) {
      onDraftChange?.(undefined)
      onCommit(draft)
    }
  }

  return (
    <SettingsRow {...row} kind="text" error={invalid ?? row.error}>
      <TextInput
        size="lg"
        type="text"
        inputMode={inputMode}
        value={draft}
        placeholder={placeholder}
        spellCheck={false}
        autoComplete="off"
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === 'Enter') commit()
          if (event.key === 'Escape' && draft !== value) {
            event.stopPropagation()
            setDraft(value)
            setInvalid(undefined)
          }
        }}
        aria-invalid={invalid ? true : undefined}
        className="settings-input"
        aria-label={row.title}
        disabled={Boolean(row.disabledReason)}
        data-testid={testId}
      />
    </SettingsRow>
  )
}

type NavigationRowProps = RowBase & {
  actionLabel: string
  onClick: () => void
}

/** A row that leads somewhere: another page, a dialog, a folder, a web page. */
export function NavigationRow({ actionLabel, onClick, testId, ...row }: NavigationRowProps) {
  return (
    <SettingsRow {...row} kind="navigation">
      <Button size="md" variant="secondary" onClick={onClick} disabled={Boolean(row.disabledReason)} data-testid={testId}>
        {actionLabel}
        <ChevronRight className="size-4" aria-hidden="true" />
      </Button>
    </SettingsRow>
  )
}
