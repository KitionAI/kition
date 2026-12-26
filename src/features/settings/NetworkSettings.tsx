import { useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { NetworkIcon as Network } from '@kition/tessera/icons/react'
import { cn } from '@/lib/cn'
import { Button } from '@kition/tessera/ui'
import { SettingsGroup, SettingsPage, SettingsRestartBar } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { SecretRow } from '@/features/settings/ui/SecretRow'
import { SelectRow, SwitchRow, TextRow } from '@/features/settings/ui/rows'
import {
  getProxyState,
  restartBackend,
  saveProxyState,
  testProxy,
} from '@/services/desktopProxy'
import {
  createDefaultDesktopProxyState,
  type DesktopProxySavePayload,
  type DesktopProxyScheme,
  type DesktopProxyState,
  type DesktopProxyTestResult,
} from '@/types/desktopProxy'
import { notify } from '@/lib/notify/notify'

const schemeOrder: DesktopProxyScheme[] = ['http', 'https', 'socks5', 'socks5h']

type ProxyField = 'enabled' | 'scheme' | 'host' | 'port' | 'username' | 'noProxy' | 'password'

function payloadOf(state: DesktopProxyState, password?: string): DesktopProxySavePayload {
  const payload: DesktopProxySavePayload = {
    enabled: state.enabled,
    scheme: state.scheme,
    host: state.host.trim(),
    port: state.port,
    username: state.username.trim(),
    noProxy: state.noProxy,
  }
  if (password !== undefined) payload.password = password
  return payload
}

/**
 * Settings › Advanced › Network: the proxy. Each change applies as soon as it is made (a field on
 * blur or Enter) and is saved while the proxy settings are complete; the password is a secret,
 * saved with its own button. The background service reads the proxy when it starts, so a saved
 * change shows "Takes effect after restart [Restart now]" at the top of the page; Kition never
 * restarts it on its own, which would interrupt work in progress.
 */
export function NetworkSettings() {
  const { t } = useTranslation('settings')
  const [form, setForm] = useState<DesktopProxyState>(createDefaultDesktopProxyState)
  const [loading, setLoading] = useState(true)
  const [testing, setTesting] = useState(false)
  const [savedAt, setSavedAt] = useState<number | null>(null)
  const [rowErrors, setRowErrors] = useState<Partial<Record<ProxyField, string>>>({})
  // The host and port as typed and not committed yet: Test and the checks use them.
  const [drafts, setDrafts] = useState<{ host?: string; port?: string }>({})
  const [restart, setRestart] = useState<'none' | 'needed' | 'restarting'>('none')
  const [restartNote, setRestartNote] = useState<{ ok: boolean; message: string } | null>(null)
  const mountedRef = useRef(false)
  const latest = useRef(form)
  const saves = useRef<Promise<void>>(Promise.resolve())

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
    }
  }, [])

  useEffect(() => {
    let cancelled = false
    void (async () => {
      try {
        const state = await getProxyState()
        if (cancelled) return
        latest.current = state
        setForm(state)
      } finally {
        if (!cancelled) setLoading(false)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [])

  const live = useMemo<DesktopProxyState>(() => ({
    ...form,
    host: drafts.host ?? form.host,
    port: drafts.port === undefined ? form.port : Number(drafts.port.trim() || 0),
  }), [drafts, form])

  const errors = useMemo(() => {
    const errs: Partial<Record<ProxyField, string>> = {}
    if (live.enabled) {
      if (!live.host.trim()) errs.host = t('network.proxy.errors.hostRequired')
      if (!Number.isInteger(live.port) || live.port < 1 || live.port > 65535) errs.port = t('network.proxy.errors.portRange')
      if (!schemeOrder.includes(live.scheme)) errs.scheme = t('network.proxy.errors.schemeRequired')
    }
    return errs
  }, [live, t])
  const complete = Object.keys(errors).length === 0

  /** Saves `state` (and the password, when given) after the saves already running. */
  function save(field: ProxyField, state: DesktopProxyState, password?: string): Promise<void> {
    const run = saves.current.then(async () => {
      try {
        const result = await saveProxyState(payloadOf(state, password))
        if (!mountedRef.current) return
        if (latest.current === state) {
          latest.current = result.state
          setForm(result.state)
        }
        setSavedAt(Date.now())
        if (result.requiresRestart) {
          setRestart('needed')
          setRestartNote(null)
        }
      } catch (error) {
        if (!mountedRef.current) throw error
        const message = (error as Error)?.message || String(error)
        // Back to what is stored; the row says why.
        const back = await getProxyState().catch(() => null)
        if (back && mountedRef.current) {
          latest.current = back
          setForm(back)
        }
        setRowErrors((current) => ({ ...current, [field]: message }))
        throw error
      }
    })
    saves.current = run.catch(() => {})
    return run
  }

  /** Applies a change to one field, and saves it when the proxy settings are complete. */
  function change<K extends keyof DesktopProxyState>(field: K & ProxyField, value: DesktopProxyState[K]) {
    const next = { ...latest.current, [field]: value }
    latest.current = next
    setForm(next)
    setRowErrors((current) => ({ ...current, [field]: undefined }))
    if (isComplete(next)) void save(field, next).catch(() => {})
  }

  function isComplete(state: DesktopProxyState) {
    if (!state.enabled) return true
    return Boolean(state.host.trim()) && state.port >= 1 && state.port <= 65535 && schemeOrder.includes(state.scheme)
  }

  async function handleTest() {
    if (!complete) return
    setTesting(true)
    const toastId = notify.loading(t('network.proxy.testRunning'), { id: 'desktop-proxy-test' })
    try {
      const result: DesktopProxyTestResult = await testProxy(payloadOf(live))
      if (result.ok) {
        notify.success(t('network.proxy.testSuccess', { ms: result.latencyMs ?? 0 }), { id: toastId })
      } else {
        notify.error(t('network.proxy.testFailure', { message: result.message || '' }), { id: toastId })
      }
    } catch (error) {
      notify.error(
        t('network.proxy.testFailure', { message: (error as Error)?.message || String(error) }),
        { id: toastId },
      )
    } finally {
      if (mountedRef.current) setTesting(false)
    }
  }

  async function handleRestart() {
    setRestart('restarting')
    try {
      const result = await restartBackend()
      if (!mountedRef.current) return
      if (result.ok) {
        setRestart('none')
        setRestartNote({ ok: true, message: t('network.proxy.restart.restarted') })
      } else {
        setRestart('needed')
        if (result.stayed) return
        setRestartNote({ ok: false, message: t('network.proxy.restart.restartFailed', { message: result.message || '' }) })
      }
    } catch (error) {
      if (!mountedRef.current) return
      setRestart('needed')
      setRestartNote({ ok: false, message: t('network.proxy.restart.restartFailed', { message: (error as Error)?.message || String(error) }) })
    }
  }

  const banner = (
    <>
      {restart !== 'none' ? <SettingsRestartBar restarting={restart === 'restarting'} onRestart={() => void handleRestart()} /> : null}
      {restartNote ? (
        <p className={cn('settings-page-note', !restartNote.ok && 'is-error')} role={restartNote.ok ? 'status' : 'alert'}>
          {restartNote.message}
        </p>
      ) : null}
    </>
  )

  if (loading) {
    return (
      <SettingsPage title={t('sections.network.title')} description={t('network.description')}>
        <p className="settings-pane-loading">…</p>
      </SettingsPage>
    )
  }

  const off = !form.enabled

  return (
    <SettingsPage title={t('sections.network.title')} description={t('network.description')} savedAt={savedAt} banner={banner}>
      <SettingsGroup title={t('network.proxy.sectionTitle')} description={t('network.proxy.sectionDescription')}>
        <SwitchRow
          settingKey="proxy.enabled"
          title={t('network.proxy.enableTitle')}
          description={t('network.proxy.enableDescription')}
          checked={form.enabled}
          onCheckedChange={(checked) => change('enabled', checked)}
          defaultChecked={false}
          error={rowErrors.enabled}
        />
      </SettingsGroup>

      <fieldset
        disabled={off}
        // A real box (not display: contents), so the dimming applies to the fields.
        className={cn('settings-fieldset', off && 'is-off')}
      >
        <SettingsGroup>
          <SelectRow<DesktopProxyScheme>
            settingKey="proxy.scheme"
            title={t('network.proxy.schemeLabel')}
            value={form.scheme}
            options={schemeOrder.map((scheme) => ({ value: scheme, label: t(`network.proxy.schemeOptions.${scheme}`) }))}
            onChange={(scheme) => change('scheme', scheme)}
            error={rowErrors.scheme ?? errors.scheme}
          />
          <TextRow
            settingKey="proxy.host"
            title={t('network.proxy.hostLabel')}
            value={form.host}
            placeholder={t('network.proxy.hostPlaceholder')}
            onCommit={(host) => change('host', host.trim())}
            onDraftChange={(host) => setDrafts((current) => ({ ...current, host }))}
            error={rowErrors.host ?? errors.host}
          />
          <TextRow
            settingKey="proxy.port"
            title={t('network.proxy.portLabel')}
            value={form.port > 0 ? String(form.port) : ''}
            placeholder={t('network.proxy.portPlaceholder')}
            inputMode="numeric"
            validate={(text) => {
              const port = Number(text.trim())
              return text.trim() && Number.isInteger(port) && port >= 1 && port <= 65535 ? undefined : t('network.proxy.errors.portRange')
            }}
            onCommit={(text) => change('port', Number(text.trim()))}
            onDraftChange={(port) => setDrafts((current) => ({ ...current, port }))}
            error={rowErrors.port ?? errors.port}
          />
        </SettingsGroup>

        <SettingsGroup title={t('network.proxy.usernameLabel').replace(/ \(.*\)$/, '')}>
          <TextRow
            settingKey="proxy.username"
            title={t('network.proxy.usernameLabel')}
            value={form.username}
            placeholder={t('network.proxy.usernamePlaceholder')}
            onCommit={(username) => change('username', username.trim())}
            error={rowErrors.username}
          />
          <SecretRow
            settingKey="proxy.password"
            title={t('network.proxy.passwordLabel')}
            description={t('network.proxy.passwordHelp')}
            stored={form.hasPassword}
            placeholder={t('network.proxy.passwordPlaceholder')}
            onSave={(password) => save('password', latest.current, password)}
            onClear={() => save('password', latest.current, '')}
            clearLabel={t('network.proxy.passwordClearAction')}
          />
        </SettingsGroup>

        <SettingsGroup>
          <TextRow
            settingKey="proxy.noProxy"
            title={t('network.proxy.noProxyLabel')}
            description={t('network.proxy.noProxyHint')}
            value={form.noProxy}
            placeholder={t('network.proxy.noProxyPlaceholder')}
            onCommit={(noProxy) => change('noProxy', noProxy)}
            error={rowErrors.noProxy}
          />
        </SettingsGroup>
      </fieldset>

      <SettingsGroup>
        <SettingsRow title={t('network.proxy.testButton')} description={t('network.proxy.scopeNote')}>
          <Button size="md"
            variant="secondary"
            onClick={() => void handleTest()}
            disabled={testing || !complete || off}
          >
            <Network className="mr-2 size-4" aria-hidden="true" />
            {testing ? t('network.proxy.testRunning') : t('network.proxy.testButton')}
          </Button>
        </SettingsRow>
      </SettingsGroup>
    </SettingsPage>
  )
}
