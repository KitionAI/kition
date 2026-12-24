import { useId, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  ChevronRightIcon, ExternalLinkIcon, KeyRoundIcon, LaptopIcon, LoaderCircleIcon,
} from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import type { AgentStatus } from '@/api/agent'
import { isKitionAccountSessionUsable, useKitionAccount } from '@/features/account/public'
import { useDelayedFlag } from '@/lib/useDelayedFlag'
import { writeLastLocalAgent } from '../lib/agentDefault'
import { AgentLogo } from './AgentLogo'

/** The marker that stands for the Settings link in the "change this later" line. */
const SETTINGS_SLOT = '\u0000'

/** The agents to install, each install page once: Codex and Codex (terminal) are one install. */
function agentsToInstall(agents: AgentStatus[]) {
  const pages = new Set(agents.filter((agent) => agent.installed).map((agent) => agent.install_url).filter(Boolean))
  return agents.filter((agent) => {
    if (agent.installed || (agent.install_url && pages.has(agent.install_url))) return false
    if (agent.install_url) pages.add(agent.install_url)
    return true
  })
}

type AgentAiChoiceProps = {
  /** The open workspace's name: it works whatever is chosen. */
  workspaceName: string
  /** The agents that can run on this computer, installed or not. */
  agents: AgentStatus[]
  /** Signed in with a Kition account that can be used. */
  onAccountReady: () => void
  /** Settings › Models & providers, at the API key. */
  onApiKey: () => void
  /** An installed agent: the default from now on, in a new chat. */
  onUseAgent: (agent: AgentStatus) => void
  /** An agent that is not installed: its install page. */
  onInstallAgent: (agent: AgentStatus) => void
  onNotNow: () => void
  /** Settings › AI. */
  onOpenAiSettings: () => void
}

/**
 * "Choose how to use AI": what AI Chat shows in place of its starters the first time it opens with
 * no AI set up, as one card with a row for each way: a Kition account (the one primary button), an
 * API key of the person's own (the whole row opens its settings), an agent on this computer (a
 * button for each), or not now. Nothing here needs a network until a choice is made, and nothing
 * blocks the workspace.
 */
export function AgentAiChoice({
  workspaceName, agents, onAccountReady, onApiKey, onUseAgent, onInstallAgent, onNotNow, onOpenAiSettings,
}: AgentAiChoiceProps) {
  const { t } = useTranslation('agent')
  const titleId = useId()
  const kitionAccount = useKitionAccount()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const signInCancelledRef = useRef(false)
  const connecting = kitionAccount.state.status === 'connecting'

  async function signIn() {
    if (connecting) {
      signInCancelledRef.current = true
      kitionAccount.cancelConnect()
      return
    }
    signInCancelledRef.current = false
    setBusy(true)
    setError('')
    try {
      const session = await kitionAccount.ensureReady()
      if (signInCancelledRef.current) {
        signInCancelledRef.current = false
        return
      }
      if (isKitionAccountSessionUsable(session)) {
        onAccountReady()
        return
      }
      if (session) setError(t('aiChoice.account.creditsEmpty'))
      else setError(kitionAccount.state.errorMessage || t('aiChoice.account.unavailable'))
    } catch (requestError) {
      setError(requestError instanceof Error ? requestError.message : t('aiChoice.account.unavailable'))
    } finally {
      setBusy(false)
    }
  }

  const chooseAgent = (agent: AgentStatus) => {
    writeLastLocalAgent(agent.id)
    onUseAgent(agent)
  }

  const waiting = useDelayedFlag(busy || connecting, 200)
  const installed = agents.filter((agent) => agent.installed)
  const missing = agentsToInstall(agents)
  const [before = '', after = ''] = t('aiChoice.changeLater', { settings: SETTINGS_SLOT }).split(SETTINGS_SLOT)

  return (
    <section className="agent-ai-choice" aria-labelledby={titleId} data-testid="agent-ai-choice">
      <h3 id={titleId} className="agent-ai-choice__title">{t('aiChoice.title')}</h3>

      <ul className="agent-ai-choice__options">
        <li className="agent-ai-choice__option">
          <span className="agent-ai-choice__icon" aria-hidden="true">
            {waiting ? <LoaderCircleIcon className="animate-spin" /> : <AgentLogo id="kition" />}
          </span>
          <div className="agent-ai-choice__copy">
            <span className="agent-ai-choice__name">{t('aiChoice.account.title')}</span>
            <span className="agent-ai-choice__note" aria-live="polite">
              {connecting ? t('aiChoice.account.waiting') : t('aiChoice.account.description')}
            </span>
          </div>
          <Button size="sm" variant={connecting ? 'ghost' : 'primary'}
            className="agent-ai-choice__action"
            onClick={() => void signIn()}
            disabled={kitionAccount.state.status === 'loading' || (busy && !connecting)}
            data-testid="agent-ai-choice-account"
          >
            {connecting ? t('aiChoice.account.cancel') : t('aiChoice.account.action')}
          </Button>
          {error ? <p className="agent-ai-choice__error" role="alert">{error}</p> : null}
        </li>

        <li className="agent-ai-choice__option is-link">
          <span className="agent-ai-choice__icon" aria-hidden="true"><KeyRoundIcon /></span>
          <div className="agent-ai-choice__copy">
            <span className="agent-ai-choice__name">{t('aiChoice.apiKey.title')}</span>
            <span className="agent-ai-choice__note">{t('aiChoice.apiKey.description')}</span>
          </div>
          {/* The button covers its row, so a click anywhere in it opens the settings page it names. */}
          <button type="button"
            className="agent-ai-choice__open"
            title={t('aiChoice.apiKey.action')}
            onClick={onApiKey}
            data-testid="agent-ai-choice-api-key"
          >
            <span className="sr-only">{t('aiChoice.apiKey.action')}</span>
            <ChevronRightIcon aria-hidden="true" />
          </button>
        </li>

        {agents.length ? (
          <li className="agent-ai-choice__option">
            <span className="agent-ai-choice__icon" aria-hidden="true"><LaptopIcon /></span>
            <div className="agent-ai-choice__copy">
              <span className="agent-ai-choice__name">{t('aiChoice.agents.title')}</span>
              <span className="agent-ai-choice__note">{installed.length ? t('aiChoice.agents.description') : t('aiChoice.agents.installDescription')}</span>
            </div>
            <ul className="agent-ai-choice__agents" aria-label={t('aiChoice.agents.title')}>
              {installed.map((agent) => (
                <li key={agent.id} data-testid={`agent-ai-choice-agent-${agent.id}`}>
                  <Button size="xs" variant="secondary"
                    aria-label={t('aiChoice.agents.useLabel', { agent: agent.name })}
                    onClick={() => chooseAgent(agent)}
                  >
                    <AgentLogo id={agent.id} />
                    {agent.name}
                  </Button>
                  <span className="sr-only">{t('aiChoice.agents.installed')}</span>
                </li>
              ))}
              {missing.map((agent) => (
                <li key={agent.id} data-testid={`agent-ai-choice-agent-${agent.id}`}>
                  {agent.install_url ? (
                    <Button size="xs" variant="secondary"
                      className="agent-ai-choice__install"
                      onClick={() => onInstallAgent(agent)}
                    >
                      <AgentLogo id={agent.id} />
                      {t('emptyState.localAgents.install', { agent: agent.name })}
                      <ExternalLinkIcon aria-hidden="true" />
                    </Button>
                  ) : <span className="agent-ai-choice__note">{agent.name}</span>}
                  <span className={agent.install_url ? 'sr-only' : 'agent-ai-choice__note'}>{t('aiChoice.agents.notInstalled')}</span>
                </li>
              ))}
            </ul>
          </li>
        ) : null}
      </ul>

      <div className="agent-ai-choice__footer">
        <p className="agent-ai-choice__later">
          {/* Two sentences: a language that parts them with a space ends the first with it. */}
          {t('aiChoice.optional', { workspace: workspaceName })}
          {before}
          <button type="button" className="agent-ai-choice__link" onClick={onOpenAiSettings} data-testid="agent-ai-choice-settings">
            {t('aiChoice.settingsPath')}
          </button>
          {after}
        </p>
        <Button size="sm" variant="ghost" onClick={onNotNow} data-testid="agent-ai-choice-not-now">
          {t('aiChoice.notNow')}
        </Button>
      </div>
    </section>
  )
}
