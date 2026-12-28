import { useEffect, useState } from 'react'
import type { TFunction } from 'i18next'
import { CheckIcon as Check, CopyIcon as Copy, LoaderCircleIcon as LoaderCircle } from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import type { AppsApp, AppsCommand, AppsProblem, AppsState } from '@/api/apps'
import { AgentLogo } from '@/features/agent/public'
import { SwitchRow } from '@/features/settings/ui/rows'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { copyTextToClipboard } from '@/features/support/public'
import { getCurrentLocale, useTranslation } from '@/i18n'
import { fileManagerContext } from '@/lib/fileManager'
import { useDelayedFlag } from '@/lib/useDelayedFlag'
import { useAiApps, type AiAppsStore } from './useAiApps'

/** How a person puts a `kition` in the terminal of a Kition that brings none. */
const NPM_COMMAND = 'npm install -g @kition/cli'
/** How long "Copied" stays after a copy (ms). */
const COPIED_MS = 2000
const MINUTE_MS = 60 * 1000
const HOUR_MS = 60 * MINUTE_MS

/**
 * Settings > AI apps: where the `kition` command Kition brings is, or why the computer refused it, and
 * the AI apps on this computer, each with the line that connects it and when it last used the
 * command. The person runs the line; the page changes no other app. A switch lets the person's own
 * terminals find the command.
 */
export function AiAppsSettings() {
  const { t } = useTranslation('settings')
  const store = useAiApps()
  const loading = useDelayedFlag(store.state === null && !store.failed, 200)
  const { state } = store

  return (
    <SettingsPage title={t('apps.paneTitle')} description={t('apps.paneDescription')} testId="ai-apps-settings">
      {!state && store.failed ? (
        <div className="settings-page-note is-error flex items-center justify-between gap-3" role="alert">
          {t('apps.loadFailed')}
          <Button size="sm" variant="secondary" onClick={store.refresh}>{t('apps.retry')}</Button>
        </div>
      ) : null}
      {loading ? <p className="settings-pane-loading" role="status">{t('apps.loading')}</p> : null}
      {state ? (
        <>
          {store.failed ? (
            <div className="settings-page-note flex items-center justify-between gap-3" role="status" data-testid="ai-apps-stale">
              {t('apps.stale')}
              <Button size="sm" variant="secondary" className="shrink-0" onClick={store.refresh}>{t('apps.retry')}</Button>
            </div>
          ) : null}
          <CommandProblem command={state.command} store={store} />
          <SettingsGroup>
            <CommandRow command={state.command} store={store} />
            <CommandSwitch command={state.command} store={store} />
          </SettingsGroup>
          <SettingsGroup
            title={t('apps.section')}
            description={state.apps.length ? `${t('apps.sectionDescription')} ${t('apps.openTerminal', fileManagerContext())}` : undefined}
          >
            {state.apps.length
              ? state.apps.map((app) => <AppRow key={app.id} app={app} />)
              : <p className="settings-pane-empty" data-testid="ai-apps-none">{t('apps.none')}</p>}
          </SettingsGroup>
          <SettingsGroup title={t('apps.terminal')}>
            <TerminalSwitch state={state} store={store} />
            <TerminalRow state={state} />
          </SettingsGroup>
        </>
      ) : null}
    </SettingsPage>
  )
}

/** A refusal in the person's language, with the system's own reason in it. */
function problemText(t: TFunction<'settings'>, { kind, path, also, why }: AppsProblem): string {
  return t(`apps.problem.${kind}`, { path: path ?? '', also: also ?? '', why: why ?? '' })
}

/** The computer refused the command, or did not let it go: the system's reason, what to do, and Try again. */
function CommandProblem({ command, store }: { command: AppsCommand; store: AiAppsStore }) {
  const { t } = useTranslation('settings')
  const { problem } = command
  if (command.state !== 'failed' || !problem || store.wanted !== null) return null
  return (
    <div className="settings-page-note is-error flex items-center justify-between gap-3" role="alert" data-testid="ai-apps-problem">
      <div className="min-w-0 space-y-0.5 break-words">
        <strong className="font-medium">{t(command.offBy ? 'apps.left' : 'apps.failed')}</strong>
        <p>{problemText(t, problem)}</p>
        <p>{t('apps.works')}</p>
      </div>
      <Button
        size="sm"
        variant="secondary"
        className="shrink-0"
        // As the switch: a Kition that was started without the command changes nothing.
        disabled={command.offBy === 'environment'}
        onClick={() => void store.retry()}
        data-testid="ai-apps-retry"
      >
        {t('apps.retry')}
      </Button>
    </div>
  )
}

/** Where the command is, to copy; on its way, off, or not part of this build. */
function CommandRow({ command, store }: { command: AppsCommand; store: AiAppsStore }) {
  const { t } = useTranslation('settings')
  if (command.state === 'placing' || store.wanted) {
    return (
      <SettingsRow title={t('apps.placing')}>
        <LoaderCircle className="size-4 animate-spin text-muted-foreground" aria-hidden="true" />
      </SettingsRow>
    )
  }
  const other = command.other ? t('apps.other', { path: command.other }) : undefined
  if (!command.path) {
    // A refusal is told above.
    if (command.state === 'failed') return null
    if (command.offBy === 'place') return <SettingsRow title={t('apps.passing')} description={t('apps.passingDescription')} note={other} />
    return <SettingsRow title={t(command.state === 'off' ? 'apps.off' : 'apps.absent')} note={other} />
  }
  const earlier = command.state === 'failed'
  return (
    <SettingsRow
      title={earlier ? t('apps.earlier', { version: command.version ?? '' }) : t('apps.placed')}
      description={t('apps.placedDescription')}
      note={other}
    >
      <CopyText text={command.path} label={t('apps.copyPath')} testId="ai-apps-path" />
    </SettingsRow>
  )
}

function CommandSwitch({ command, store }: { command: AppsCommand; store: AiAppsStore }) {
  const { t } = useTranslation('settings')
  if (command.state === 'absent') return null
  // Windows' uninstaller takes the command away; the other systems have none.
  const uninstaller = window.__KITION_DESKTOP__?.platform === 'win32'
  // Neither is for this window to change: how Kition was started, and where it is.
  const disabledReason = command.offBy === 'environment' ? t('apps.environment') : command.offBy === 'place' ? t('apps.passingSwitch') : undefined
  return (
    <SwitchRow
      title={t('apps.keep')}
      description={uninstaller ? t('apps.keepDescription') : `${t('apps.keepDescription')} ${t('apps.keepBeforeDelete')}`}
      checked={store.wanted ?? !command.offBy}
      onCheckedChange={(enabled) => void store.setEnabled(enabled)}
      disabledReason={disabledReason}
      error={store.refused === null ? undefined : typeof store.refused === 'string' ? store.refused : problemText(t, store.refused)}
      testId="ai-apps-switch"
    />
  )
}

/** An app, when it last used the command, and the line that connects it. */
function AppRow({ app }: { app: AppsApp }) {
  const { t } = useTranslation('settings')
  const when = app.used === null ? null : usedWhen(app.used, getCurrentLocale(), { justNow: t('apps.justNow'), lastHour: t('apps.lastHour') })
  return (
    <div data-testid="ai-app" data-app={app.id}>
      <SettingsRow
        title={app.name}
        icon={<AgentLogo id={app.id} />}
        description={when ? <span data-testid="ai-app-used">{t('apps.used', { when })}</span> : undefined}
        note={app.line ? undefined : t('apps.noLine')}
      >
        {app.line ? <CopyText text={app.line} label={t('apps.copyLine', { app: app.name })} testId="ai-app-line" /> : null}
      </SettingsRow>
    </div>
  )
}

/** Whether the person's new terminals find the command; what to add by hand where Kition cannot. */
function TerminalSwitch({ state, store }: { state: AppsState; store: AiAppsStore }) {
  const { t } = useTranslation('settings')
  const { inTerminal, command } = state
  if (!inTerminal) return null
  const byHand = <CopyText text={inTerminal.byHand} label={t('apps.copyByHand')} testId="ai-apps-by-hand" />
  if (inTerminal.state === 'unknown') {
    if (!command.path) return null
    return <SettingsRow title={t('apps.typing')} description={t('apps.inTerminalUnknown')}>{byHand}</SettingsRow>
  }
  const on = inTerminal.state === 'on'
  const { wanted, refused } = store.terminal
  const file = inTerminal.files.join(', ')
  return (
    <>
      <SwitchRow
        title={t('apps.inTerminal')}
        description={file ? t('apps.inTerminalFile', { file }) : t('apps.inTerminalPath')}
        checked={wanted ?? on}
        onCheckedChange={(enabled) => void store.setTerminal(enabled)}
        disabledReason={!on && !command.path ? t('apps.inTerminalAbsent') : undefined}
        error={refused === null ? undefined : typeof refused === 'string' ? refused : problemText(t, refused)}
        testId="ai-apps-in-terminal"
      />
      {refused !== null && !on ? (
        <SettingsRow title={t('apps.byHand')} description={file ? t('apps.byHandFile', { file }) : t('apps.byHandPath')}>{byHand}</SettingsRow>
      ) : null}
    </>
  )
}

/** What typing `kition` in a terminal starts, as far as Kition can tell without starting it. */
function TerminalRow({ state }: { state: AppsState }) {
  const { t } = useTranslation('settings')
  const { typed, terminal, command: { version } } = state
  if (typed === 'own') {
    return (
      <div data-testid="ai-apps-terminal">
        <SettingsRow title={t('apps.typing')} description={t('apps.terminalOwn')} />
      </div>
    )
  }
  if (!terminal) {
    // The switch says it.
    if (state.inTerminal) return null
    return (
      <SettingsRow title={t('apps.typing')} description={t('apps.terminalNone')}>
        <CopyText text={NPM_COMMAND} label={t('apps.copyNpm')} testId="ai-apps-npm" />
      </SettingsRow>
    )
  }
  const maybe = typed === 'maybe'
  const which = maybe ? 'terminalMaybe' : !terminal.version ? 'terminalUnknown' : terminal.npm ? 'terminalNpm' : 'terminalOther'
  const sentences = [
    t(`apps.${which}`, { version: terminal.version ?? '', path: terminal.path }),
    !maybe && terminal.version && version ? t('apps.both', { version }) : '',
    terminal.older ? t('apps.terminalOlder') : '',
  ]
  return (
    <div data-testid="ai-apps-terminal">
      <SettingsRow title={t('apps.typing')} description={sentences.filter(Boolean).join(' ')} />
    </div>
  )
}

/** A line to paste elsewhere, whole and to select, with Copy, which says when it could not; under the row's own text. */
function CopyText({ text, label, testId }: { text: string; label: string; testId: string }) {
  const { t } = useTranslation('settings')
  const [done, setDone] = useState<'copied' | 'failed' | null>(null)
  const copied = done === 'copied'

  useEffect(() => {
    if (!copied) return
    const timer = window.setTimeout(() => setDone(null), COPIED_MS)
    return () => window.clearTimeout(timer)
  }, [copied])

  const copy = () => copyTextToClipboard(text).then(() => setDone('copied'), () => setDone('failed'))

  return (
    <div className="settings-copy-text">
      <code data-testid={testId}>{text}</code>
      <Button size="sm" variant="secondary" className="shrink-0" onClick={() => void copy()} aria-label={label} data-testid={`${testId}-copy`}>
        {copied ? <Check className="size-4" aria-hidden="true" /> : <Copy className="size-4" aria-hidden="true" />}
        {t(copied ? 'apps.copied' : 'apps.copy')}
      </Button>
      {done === 'failed' ? <p className="settings-copy-failed" role="alert">{t('apps.copyFailed')}</p> : null}
    </div>
  )
}

/** When an app last used the command, in `locale`'s words. The command notes it once an hour at most: a
 * note of this hour says no more than that. */
function usedWhen(used: number, locale: string, words: { justNow: string; lastHour: string }): string {
  const passed = Date.now() - used
  const hours = Math.floor(passed / HOUR_MS)
  if (hours < 1) return passed < 5 * MINUTE_MS ? words.justNow : words.lastHour
  const relative = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' })
  if (hours < 24) return relative.format(-hours, 'hour')
  const days = Math.floor(hours / 24)
  if (days < 7) return relative.format(-days, 'day')
  return new Date(used).toLocaleDateString(locale, { year: 'numeric', month: 'numeric', day: 'numeric' })
}
