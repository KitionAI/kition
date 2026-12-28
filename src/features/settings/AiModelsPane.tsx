import { useEffect, useState } from 'react'
import { TriangleAlertIcon as AlertTriangle, PlusIcon as Plus, RefreshCcwIcon as RefreshCcw, SearchIcon as Search } from '@kition/tessera/icons/react'
import { ProviderLogo } from '@/components/ProviderLogo'
import { cn } from '@/lib/cn'
import { Button, Disclosure } from '@kition/tessera/ui'
import {
  type KitionAccountState,
  useKitionAccount,
} from '@/features/account/hooks/useKitionAccount'
import { getKitionAccountLinks } from '@/features/account/lib/accountLinks'
import {
  isKitionAccountAuthenticated,
  isKitionAccountUsable,
} from '@/features/account/lib/accountState'
import {
  desktopProviderCatalog,
  loadDesktopSettings,
  saveDesktopSettings,
} from '@/services/desktopSettings'
import { canUseDesktopProvider } from '@/services/mediaModels'
import { syncProviderModelCatalog } from '@/services/providerModelCatalog'
import type { DesktopProviderKind, DesktopSettingsState } from '@/types/desktopSettings'
import { getCurrentLocale, useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'
import { SettingsGroup, SettingsPage } from './ui/SettingsPage'
import { SettingsRow } from './ui/SettingsRow'
import { SecretRow } from './ui/SecretRow'
import { SelectRow, TextRow } from './ui/rows'
import { useSettingsStore } from './ui/useSettingsStore'
import { useSettingsShell } from './ui/settingsShell'
import {
  customAuthSchemeOptions,
  customWireApiOptions,
  customReasoningOptions,
  hostedWebSearchVersionOptions,
} from './providerOptions'
import { DisconnectConfirmDialog } from './DisconnectConfirmDialog'

function formatSettingsDateTime(value: string) {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) {
    return value
  }
  return date.toLocaleString(getCurrentLocale(), {
    hour12: false,
  })
}

type ProviderConfig = DesktopSettingsState['providers'][DesktopProviderKind]

type ProviderFieldsProps = {
  kind: DesktopProviderKind
  provider: ProviderConfig
  /** Applies one field at once (saved by the page's store); `settingKey` names its row. */
  onPatch: (settingKey: string, patch: Partial<ProviderConfig>) => void
  errorOf: (settingKey: string) => string | undefined
}

type ConnectionProps = ProviderFieldsProps & {
  /** Saves the typed API key; a throw shows on its row. */
  onSaveApiKey: (apiKey: string) => Promise<void>
  /** Removes the stored API key of a provider that is not connected (a connected one is disconnected). */
  onClearApiKey: () => Promise<void>
  kitionAccount: KitionAccountState
  onKitionAccountConnect: () => void
  onKitionAccountCancel: () => void
  onKitionAccountTopup: () => void
}

function ProviderConnectionFields({
  kind,
  provider,
  onPatch,
  errorOf,
  onSaveApiKey,
  onClearApiKey,
  kitionAccount,
  onKitionAccountConnect,
  onKitionAccountCancel,
  onKitionAccountTopup,
}: ConnectionProps) {
  const { t } = useTranslation('settings')
  if (kind === 'kition_console') {
    return (
      <SettingsRow title={t('models.portalSession')} description={t('models.portalSessionDescription')}>
        <div className="flex min-w-52 flex-col items-end gap-2">
          <span className="text-sm text-muted-foreground" data-testid="kition-account-status">
            {kitionAccount.status === 'ready'
              ? t('models.kitionAccountConnected')
              : kitionAccount.status === 'credits_low'
                ? t('models.kitionAccountCreditsLow')
                : kitionAccount.status === 'credits_empty'
                  ? t('models.kitionAccountCreditsEmpty')
              : kitionAccount.status === 'connecting'
                ? t('models.kitionAccountConnecting')
                : kitionAccount.status === 'loading'
                  ? t('models.kitionAccountChecking')
                  : kitionAccount.status === 'temporary_error'
                    ? t('models.kitionAccountUnavailable')
                    : kitionAccount.status === 'expired'
                      ? t('models.kitionAccountExpired')
                    : t('models.kitionAccountSignedOut')}
          </span>
          {isKitionAccountUsable(kitionAccount.status) ? null : (
            <Button
              size="sm"
              variant={kitionAccount.status === 'connecting' ? 'secondary' : 'primary'}
              disabled={kitionAccount.status === 'loading'}
              onClick={kitionAccount.status === 'credits_empty'
                ? onKitionAccountTopup
                : kitionAccount.status === 'connecting'
                  ? onKitionAccountCancel
                  : onKitionAccountConnect}
              data-testid="kition-account-connect"
            >
              {kitionAccount.status === 'credits_empty'
                ? t('models.kitionAccountTopup')
                : kitionAccount.status === 'connecting'
                ? t('models.kitionAccountCancel')
                : kitionAccount.status === 'temporary_error'
                  ? t('models.kitionAccountRetry')
                  : t('models.kitionAccountSignIn')}
            </Button>
          )}
        </div>
      </SettingsRow>
    )
  }
  return (
    <>
      {kind === 'custom' ? (
        <TextRow
          settingKey="providers.baseUrl"
          title={t('models.baseUrl')}
          value={provider.baseUrl ?? ''}
          placeholder={t('models.baseUrlPlaceholder')}
          inputMode="url"
          onCommit={(baseUrl) => onPatch('providers.baseUrl', { baseUrl: baseUrl.trim() })}
          error={errorOf('providers.baseUrl')}
        />
      ) : null}
      <SecretRow
        settingKey="providers.apiKey"
        title={t('models.apiKey')}
        description={kind === 'custom' ? undefined : t('models.apiKeyDescription')}
        stored={Boolean(provider.apiKey)}
        placeholder={t(
          kind === 'anthropic'
            ? 'models.apiKeyPlaceholderAnthropic'
            : kind === 'openai' || kind === 'kimi'
              ? 'models.apiKeyPlaceholderOpenai'
              : 'models.apiKeyPlaceholder',
        )}
        onSave={onSaveApiKey}
        onClear={provider.enabled ? undefined : onClearApiKey}
      />
    </>
  )
}

function ProviderAdvancedFields({ kind, provider, onPatch, errorOf }: ProviderFieldsProps) {
  const { t } = useTranslation('settings')
  // `xhigh` and `max` are Claude effort levels; other wires take up to `high`.
  const reasoningOptions = customReasoningOptions.filter((option) =>
    (option !== 'xhigh' && option !== 'max')
    || kind === 'anthropic'
    || provider.wireApi === 'anthropic_messages')
  return (
    <>
      <TextRow
        settingKey="providers.modelsPath"
        title={t('models.modelsEndpoint')}
        description={t('models.modelsEndpointDescription')}
        value={provider.modelsPath ?? ''}
        placeholder={t('models.modelsPathPlaceholder')}
        onCommit={(modelsPath) => onPatch('providers.modelsPath', { modelsPath: modelsPath.trim() })}
        error={errorOf('providers.modelsPath')}
      />
      {kind === 'custom' ? (
        <>
          <SelectRow<ProviderConfig['authScheme']>
            settingKey="providers.authScheme"
            title={t('models.authScheme')}
            value={provider.authScheme}
            options={customAuthSchemeOptions.map((value) => ({ value, label: t(`models.authSchemes.${value}`) }))}
            onChange={(authScheme) => onPatch('providers.authScheme', { authScheme })}
            error={errorOf('providers.authScheme')}
          />
          <SelectRow<ProviderConfig['wireApi']>
            settingKey="providers.wireApi"
            title={t('models.wireApi')}
            value={provider.wireApi}
            options={customWireApiOptions.map((value) => ({ value, label: t(`models.wireApis.${value}`) }))}
            onChange={(wireApi) => onPatch('providers.wireApi', { wireApi })}
            error={errorOf('providers.wireApi')}
          />
        </>
      ) : null}
      {kind === 'custom' || kind === 'anthropic' ? (
        <SelectRow<ProviderConfig['reasoningEffort']>
          settingKey="providers.reasoningEffort"
          title={t('models.reasoningEffort')}
          value={provider.reasoningEffort}
          options={reasoningOptions.map((value) => ({ value, label: t(`models.reasoning.${value}`) }))}
          onChange={(reasoningEffort) => onPatch('providers.reasoningEffort', { reasoningEffort })}
          error={errorOf('providers.reasoningEffort')}
        />
      ) : null}
    </>
  )
}

type ProviderInUseProps = {
  kind: DesktopProviderKind
  provider: ProviderConfig
  inUse: boolean
  /** Whether the provider can answer now: an account with credits, or a key and its models. */
  usable: boolean
  accountStatus: KitionAccountState['status']
  onUse: () => void
  error?: string
}

/** What is missing before AI can use the provider: a key of `settings.json`'s `models`. */
function missingForAi(kind: DesktopProviderKind, provider: ProviderConfig, accountStatus: KitionAccountState['status']) {
  if (kind === 'kition_console') {
    if (accountStatus === 'credits_empty') return 'models.aiProviderNeedsCredits'
    // An account still being read, or one that cannot be reached now, is said on its own row.
    return accountStatus === 'loading' || accountStatus === 'temporary_error' ? 'models.aiProviderDescription' : 'models.aiProviderNeedsAccount'
  }
  if (kind === 'custom' && !provider.baseUrl) return 'models.aiProviderNeedsBaseUrl'
  return provider.apiKey ? 'models.aiProviderNeedsSync' : 'models.aiProviderNeedsKey'
}

/** Whether AI uses this provider, the button that makes it so, and else what is missing before it can. */
function ProviderInUseRow({ kind, provider, inUse, usable, accountStatus, onUse, error }: ProviderInUseProps) {
  const { t } = useTranslation('settings')
  return (
    <SettingsRow
      settingKey="models.activeProvider"
      title={t('models.aiProvider')}
      description={t(usable ? 'models.aiProviderDescription' : missingForAi(kind, provider, accountStatus))}
      error={error}
    >
      {inUse ? (
        <span className="text-sm text-muted-foreground" data-testid="provider-in-use">{t('models.aiProviderInUse')}</span>
      ) : usable ? (
        <Button size="sm" variant="secondary" onClick={onUse}>{t('models.aiProviderUse')}</Button>
      ) : null}
    </SettingsRow>
  )
}

/** Which providers show the row of a setting (the others have no such field); a row not listed is on every one. */
const providerRowShown: Partial<Record<string, (kind: DesktopProviderKind) => boolean>> = {
  'providers.apiKey': (kind) => kind !== 'kition_console',
  'providers.baseUrl': (kind) => kind === 'custom',
  'providers.modelsPath': (kind) => kind !== 'kition_console',
  'providers.authScheme': (kind) => kind === 'custom',
  'providers.wireApi': (kind) => kind === 'custom',
  'providers.reasoningEffort': (kind) => kind === 'custom' || kind === 'anthropic',
  'providers.hostedWebSearchVersion': (kind) => kind === 'kition_console',
}

/** The rows inside the provider's Advanced section, which opens when one of them is the target. */
const advancedProviderRows = new Set(['providers.modelsPath', 'providers.authScheme', 'providers.wireApi', 'providers.reasoningEffort'])

type MetadataProps = {
  count: number
  lastSyncedAt?: string
  syncing: boolean
  error?: string
  onSync: () => void
  onRetry: () => void
}

function ProviderMetadataRow({ count, lastSyncedAt, syncing, error, onSync, onRetry }: MetadataProps) {
  const { t } = useTranslation('settings')
  if (error) {
    return (
      <div className="settings-provider-metadata is-error" role="alert">
        <span><AlertTriangle className="mr-2 inline size-4" />{t('models.syncFailed', { error })}</span>
        <Button size="sm" variant="secondary" onClick={onRetry}>{t('models.retry')}</Button>
      </div>
    )
  }
  const when = lastSyncedAt ? formatSettingsDateTime(lastSyncedAt) : t('notSynced')
  return (
    <div className="settings-provider-metadata">
      <span>{t('models.modelsCount', { count, when })}</span>
      <Button size="sm" variant="secondary" onClick={onSync} disabled={syncing}>
        <RefreshCcw className={cn('mr-2 size-4', syncing && 'animate-spin')} />
        {syncing ? t('models.syncing') : t('models.syncNow')}
      </Button>
    </div>
  )
}

function KitionCloudModelCatalog({
  models,
  syncing,
  error,
  onSync,
}: {
  models: string[]
  syncing: boolean
  error?: string
  onSync: () => void
}) {
  const { t } = useTranslation('settings')
  return (
    <div className="settings-provider-model-catalog">
      <div className={cn('settings-provider-metadata', error && 'is-error')} role={error ? 'alert' : undefined}>
        <span>{error
          ? <><AlertTriangle className="mr-2 inline size-4" />{t('models.syncFailed', { error })}</>
          : t('models.kitionHostedModelsReady')}</span>
        <Button size="sm" variant="secondary" onClick={onSync} disabled={syncing}>
          <RefreshCcw className={cn('mr-2 size-4', syncing && 'animate-spin')} />
          {syncing ? t('models.syncing') : error ? t('models.retry') : t('models.syncNow')}
        </Button>
      </div>
      {models.length ? (
        <ul className="settings-provider-model-list" data-testid="kition-cloud-model-list">
          {models.map((model) => <li key={model}>{model}</li>)}
        </ul>
      ) : syncing ? null : (
        <p className="settings-provider-model-empty">{t('models.noModelsReturned')}</p>
      )}
    </div>
  )
}

/**
 * Settings › Models & providers: the providers Kition Agent uses. Every field applies and is saved
 * at once; an API key is a secret, saved with its own button.
 */
export function AiModelsPane() {
  const { t } = useTranslation('settings')
  const kitionAccount = useKitionAccount()
  const kitionAccountLinks = getKitionAccountLinks(kitionAccount.state.session)
  const store = useSettingsStore()
  const settings = store.settings
  const [activeKind, setActiveKind] = useState<DesktopProviderKind | null>(null)
  // The last listing of a provider's models: whose it is, whether it runs, and why it failed.
  const [listing, setListing] = useState<{ kind: DesktopProviderKind; running: boolean; error?: string } | null>(null)
  const [cloudSyncing, setCloudSyncing] = useState(false)
  const [cloudSyncError, setCloudSyncError] = useState<string | undefined>(undefined)
  const [confirmDisconnect, setConfirmDisconnect] = useState(false)
  const [disconnecting, setDisconnecting] = useState(false)
  const [disconnectError, setDisconnectError] = useState<string | undefined>(undefined)
  const [providerSearch, setProviderSearch] = useState('')
  const [advancedOpen, setAdvancedOpen] = useState(false)
  const { target } = useSettingsShell()

  useEffect(() => {
    if (!store.loading) setActiveKind((current) => current ?? settings.models.activeProvider)
  }, [settings.models.activeProvider, store.loading])

  // A search result or a deep link: the provider it names (`intent`), or one that has the row, and
  // the Advanced section when the row is in it.
  useEffect(() => {
    if (!target || store.loading) return
    const named = desktopProviderCatalog.find((provider) => provider.kind === target.intent)?.kind
    const shown = target.row ? providerRowShown[target.row] : undefined
    setActiveKind((current) => {
      const kind = named ?? current ?? settings.models.activeProvider
      if (!shown || shown(kind)) return kind
      return desktopProviderCatalog.find((provider) => shown(provider.kind))?.kind ?? kind
    })
    if (target.row && advancedProviderRows.has(target.row)) setAdvancedOpen(true)
    // Only a new target moves the page; the stored provider changing under it does not.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target, store.loading])

  const settingsLoaded = !store.loading
  const adopt = store.adopt
  const accountStatus = kitionAccount.state.status
  useEffect(() => {
    if (!settingsLoaded || !isKitionAccountUsable(accountStatus)) return
    let cancelled = false
    setCloudSyncing(true)
    setCloudSyncError(undefined)
    loadDesktopSettings()
      .then((current) => syncProviderModelCatalog(
        current,
        'kition_console',
        t('models.noModelsReturned'),
        false,
      ))
      .then((persisted) => {
        if (!cancelled) adopt(persisted)
      })
      .catch((error) => {
        if (!cancelled) setCloudSyncError(error instanceof Error ? error.message : t('models.unknownError'))
      })
      .finally(() => {
        if (!cancelled) setCloudSyncing(false)
      })
    return () => {
      cancelled = true
    }
  }, [accountStatus, adopt, settingsLoaded, t])

  if (store.loading || !activeKind) {
    return (
      <SettingsPage title={t('models.paneTitle')} description={t('models.paneDescription')}>
        <p className="settings-pane-loading">{t('models.loading')}</p>
      </SettingsPage>
    )
  }

  const kind = activeKind
  const catalogEntry = desktopProviderCatalog.find((p) => p.kind === kind)!
  const activeProvider = settings.providers[kind]
  const providerQuery = providerSearch.trim().toLowerCase()
  const visibleProviders = providerQuery
    ? desktopProviderCatalog.filter((provider) => (
      `${provider.label} ${provider.sublabel} ${provider.descriptor}`.toLowerCase().includes(providerQuery)
    ))
    : desktopProviderCatalog
  const connected = kind === 'kition_console'
    ? isKitionAccountAuthenticated(kitionAccount.state.status)
    : activeProvider.enabled
  const usable = kind === 'kition_console'
    ? isKitionAccountUsable(kitionAccount.state.status)
    : canUseDesktopProvider(kind, activeProvider)
  const shownListing = listing?.kind === kind ? listing : null

  function patchProvider(settingKey: string, patch: Partial<ProviderConfig>) {
    store.apply(settingKey, (current) => ({
      ...current,
      providers: { ...current.providers, [kind]: { ...current.providers[kind], ...patch } },
    }))
  }

  /** Saves a typed key, and with it connects the provider: until its models are listed, AI has none of it. */
  async function saveApiKey(apiKey: string) {
    const current = await loadDesktopSettings()
    const saved = await saveDesktopSettings({
      ...current,
      providers: { ...current.providers, [kind]: { ...current.providers[kind], apiKey } },
    })
    adopt(saved)
    // A new key of a provider that is connected already changes nothing about which one is in use.
    if (kind !== 'custom' || saved.providers.custom.baseUrl) void listModels(!current.providers[kind].enabled)
  }

  function putInUse() {
    store.apply('models.activeProvider', (current) => ({ ...current, models: { ...current.models, activeProvider: kind } }))
  }

  /** Removes what is stored to sign in to the provider, which is then off. */
  async function forgetProvider() {
    const current = await loadDesktopSettings()
    const next: DesktopSettingsState = {
      ...current,
      providers: {
        ...current.providers,
        [kind]: { ...current.providers[kind], enabled: false, apiKey: '', accessToken: '', refreshToken: '' },
      },
    }
    // Without clearProviderSecrets a blank key falls back to the stored one.
    adopt(await saveDesktopSettings(next, { clearProviderSecrets: [kind] }))
  }

  /** Lists the models of the provider shown, which connects it; `activate` also puts it in use. */
  async function listModels(activate: boolean) {
    setListing({ kind, running: true })
    let error: string | undefined
    try {
      adopt(await syncProviderModelCatalog(await loadDesktopSettings(), kind, t('models.noModelsReturned'), activate))
    } catch (err) {
      error = err instanceof Error ? err.message : t('models.unknownError')
    }
    // Another provider's listing may have begun meanwhile: that one is shown.
    setListing((current) => (current?.kind === kind ? { kind, running: false, error } : current))
  }

  async function handleCloudSync() {
    setCloudSyncing(true)
    setCloudSyncError(undefined)
    try {
      adopt(await syncProviderModelCatalog(await loadDesktopSettings(), 'kition_console', t('models.noModelsReturned'), false))
    } catch (error) {
      setCloudSyncError(error instanceof Error ? error.message : t('models.unknownError'))
    } finally {
      setCloudSyncing(false)
    }
  }

  async function handleDisconnect() {
    setDisconnecting(true)
    setDisconnectError(undefined)
    try {
      if (kind === 'kition_console') {
        await kitionAccount.logout()
        adopt(await loadDesktopSettings())
        setConfirmDisconnect(false)
        return
      }
      await forgetProvider()
      setConfirmDisconnect(false)
    } catch (err) {
      setDisconnectError(err instanceof Error ? err.message : t('models.unknownError'))
    } finally {
      setDisconnecting(false)
    }
  }

  return (
    <SettingsPage title={t('models.paneTitle')} description={t('models.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup title={t('models.providersSection')} className="settings-section--plain">
        <div className="settings-provider-layout">
          <aside className="settings-provider-rail">
            <label className="settings-provider-search">
              <Search className="size-4" aria-hidden="true" />
              <input
                type="search"
                value={providerSearch}
                onChange={(event) => setProviderSearch(event.target.value)}
                placeholder={t('models.searchProviders')}
                aria-label={t('models.searchProviders')}
              />
            </label>
            {visibleProviders.map((provider) => {
              const current = settings.providers[provider.kind]
              const on = provider.kind === 'kition_console'
                ? isKitionAccountUsable(kitionAccount.state.status)
                : current.enabled
              return (
                <button
                  key={provider.kind}
                  type="button"
                  className={cn('settings-provider-row', kind === provider.kind && 'is-active')}
                  onClick={() => setActiveKind(provider.kind)}
                >
                  <ProviderLogo kind={provider.kind} className="size-5" />
                  <span className="settings-provider-name">
                    <strong>{provider.label}</strong>
                    <em>{provider.sublabel}</em>
                  </span>
                  <span className={cn('settings-provider-dot', on && 'is-on')} title={on ? t('models.kitionAccountConnected') : undefined} />
                </button>
              )
            })}
            {!visibleProviders.length ? <p className="px-3 py-4 text-sm text-muted-foreground">{t('models.noProvidersFound')}</p> : null}
            <Button
              size="md"
              variant="ghost"
              className="settings-provider-add"
              onClick={() => { setProviderSearch(''); setActiveKind('custom') }}
            ><Plus className="size-4" />{t('models.addCustom')}</Button>
          </aside>
          <div className="settings-provider-editor">
            <header className="settings-provider-editor-head">
              <div>
                <h3>{catalogEntry.label}</h3>
                <p>{catalogEntry.descriptor}</p>
              </div>
              {connected ? (
                <Button size="sm" variant="ghost" className="text-destructive" onClick={() => setConfirmDisconnect(true)}>
                  {t('models.disconnect')}
                </Button>
              ) : null}
            </header>
            <SettingsGroup title={t('models.connectionSection')}>
              <ProviderInUseRow
                kind={kind}
                provider={activeProvider}
                inUse={usable && settings.models.activeProvider === kind}
                usable={usable}
                accountStatus={kitionAccount.state.status}
                onUse={putInUse}
                error={store.errorOf('models.activeProvider')}
              />
              <ProviderConnectionFields
                kind={kind}
                provider={activeProvider}
                onPatch={patchProvider}
                errorOf={store.errorOf}
                onSaveApiKey={saveApiKey}
                onClearApiKey={forgetProvider}
                kitionAccount={kitionAccount.state}
                onKitionAccountConnect={() => void kitionAccount.ensureReady()}
                onKitionAccountCancel={kitionAccount.cancelConnect}
                onKitionAccountTopup={() => void openExternalURL(kitionAccountLinks.topup)}
              />
            </SettingsGroup>
            {kind === 'kition_console' ? null : (
              <Disclosure title={t('models.advancedSection')} open={advancedOpen} onOpenChange={setAdvancedOpen}>
                <SettingsGroup>
                  <ProviderAdvancedFields
                    kind={kind}
                    provider={activeProvider}
                    onPatch={patchProvider}
                    errorOf={store.errorOf}
                  />
                </SettingsGroup>
              </Disclosure>
            )}
            {kind === 'kition_console' ? (
              isKitionAccountUsable(kitionAccount.state.status) ? (
                <>
                  <KitionCloudModelCatalog
                    models={activeProvider.discoveredModels || []}
                    syncing={cloudSyncing}
                    error={cloudSyncError}
                    onSync={() => void handleCloudSync()}
                  />
                  <SettingsGroup>
                    <SelectRow<ProviderConfig['hostedWebSearchVersion']>
                      settingKey="providers.hostedWebSearchVersion"
                      title={t('models.webSearchVersion')}
                      value={activeProvider.hostedWebSearchVersion}
                      options={hostedWebSearchVersionOptions.map((value) => ({ value, label: t(`models.webSearchVersions.${value}`) }))}
                      onChange={(hostedWebSearchVersion) => patchProvider('providers.hostedWebSearchVersion', { hostedWebSearchVersion })}
                      error={store.errorOf('providers.hostedWebSearchVersion')}
                    />
                  </SettingsGroup>
                </>
              ) : (
                <div className="settings-provider-metadata">
                  <span>{kitionAccount.state.status === 'credits_empty'
                    ? t('models.kitionHostedModelsTopup')
                    : t('models.kitionHostedModelsSignIn')}</span>
                </div>
              )
            ) : (
              <ProviderMetadataRow
                count={activeProvider.discoveredModels?.length ?? 0}
                lastSyncedAt={activeProvider.lastSyncedAt}
                syncing={Boolean(shownListing?.running)}
                error={shownListing?.error}
                onSync={() => void listModels(true)}
                onRetry={() => void listModels(true)}
              />
            )}
          </div>
        </div>
      </SettingsGroup>
      {confirmDisconnect ? (
        <DisconnectConfirmDialog
          providerName={catalogEntry.label}
          pending={disconnecting}
          error={disconnectError}
          onCancel={() => { setConfirmDisconnect(false); setDisconnectError(undefined) }}
          onConfirm={handleDisconnect}
        />
      ) : null}
    </SettingsPage>
  )
}
