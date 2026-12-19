import { useEffect, useState } from 'react'
import { CheckIcon as Check } from '@kition/tessera/icons/react'
import { Button, PasswordInput } from '@kition/tessera/ui'
import { useTranslation } from '@/i18n'
import { SettingsRow, type SettingsRowProps } from './SettingsRow'
import { useSettingsShell } from './settingsShell'

type SecretRowProps = Omit<SettingsRowProps, 'children' | 'onReset' | 'controlId' | 'kind' | 'settingKey' | 'error'> & {
  settingKey: string
  /** A value is stored: the empty field says so, and Clear removes it. */
  stored: boolean
  placeholder?: string
  /** Saves the typed value; a throw shows its message on the row. */
  onSave: (value: string) => Promise<void>
  /** Removes the stored value (offered only while one is stored). */
  onClear?: () => Promise<void>
  clearLabel?: string
  testId?: string
}

/** How long the row's "Saved" stays (ms). */
const SAVED_MS = 2200

/**
 * A secret (an API key, a password): type it, then Save, then an inline "Saved" or the error. The
 * only settings that wait for a button; leaving the page with one typed and not saved asks first.
 */
export function SecretRow({
  settingKey, stored, placeholder, onSave, onClear, clearLabel, testId, ...row
}: SecretRowProps) {
  const { t } = useTranslation('settings')
  const { setUnsavedSecret } = useSettingsShell()
  const [draft, setDraft] = useState('')
  const [saving, setSaving] = useState(false)
  const [saved, setSaved] = useState(false)
  const [error, setError] = useState<string | undefined>(undefined)

  useEffect(() => {
    setUnsavedSecret(settingKey, draft !== '')
  }, [draft, setUnsavedSecret, settingKey])
  useEffect(() => () => setUnsavedSecret(settingKey, false), [setUnsavedSecret, settingKey])
  useEffect(() => {
    if (!saved) return
    const id = window.setTimeout(() => setSaved(false), SAVED_MS)
    return () => window.clearTimeout(id)
  }, [saved])

  async function run(action: () => Promise<void>) {
    setSaving(true)
    setError(undefined)
    setSaved(false)
    try {
      await action()
      setDraft('')
      setSaved(true)
    } catch (failure) {
      setError(failure instanceof Error && failure.message ? failure.message : t('common.saveFailed'))
    } finally {
      setSaving(false)
    }
  }

  const save = () => {
    if (draft && !saving) void run(() => onSave(draft))
  }

  return (
    <SettingsRow {...row} settingKey={settingKey} kind="secret" error={error}>
      <div className="settings-secret">
        <PasswordInput
          size="lg"
          className="settings-input"
          value={draft}
          autoComplete="off"
          spellCheck={false}
          placeholder={stored && !draft ? '••••••••' : placeholder}
          onChange={(event) => {
            setDraft(event.target.value)
            setSaved(false)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter') save()
          }}
          aria-label={row.title}
          disabled={Boolean(row.disabledReason) || saving}
          data-testid={testId}
        />
        <div className="settings-secret-actions">
          <Button size="sm" variant="primary" onClick={save} disabled={!draft || saving || Boolean(row.disabledReason)}>
            {saving ? t('secret.saving') : t('secret.save')}
          </Button>
          {stored && !draft && onClear ? (
            <Button size="sm" variant="ghost" onClick={() => void run(onClear)} disabled={saving || Boolean(row.disabledReason)}>
              {clearLabel ?? t('secret.clear')}
            </Button>
          ) : null}
          {saved ? (
            <span className="settings-secret-saved" role="status">
              <Check className="size-3.5" aria-hidden="true" />
              {t('common.saved')}
            </span>
          ) : null}
        </div>
      </div>
    </SettingsRow>
  )
}
