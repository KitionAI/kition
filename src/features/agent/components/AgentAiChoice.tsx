import { useId, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  CloudIcon, KeyRoundIcon, LaptopIcon, LoaderCircleIcon,
} from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import type { AgentStatus } from '@/api/agent'
import { isKitionAccountSessionUsable, useKitionAccount } from '@/features/account/public'
import { writeLastLocalAgent } from '../lib/agentDefault'
import { AgentMonogram } from './AgentPicker'

/** The marker that stands for the Settings link in the "change this later" line. */
const SETTINGS_SLOT = '\u0000'

type AgentAiChoiceProps = {
  /** The open workspace's name: its files stay on this computer whatever is chosen. */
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
 * no AI set up. A Kition account, an API key of the person's own, an agent on this computer, or not
 * now; nothing here needs a network until a choice is made, and nothing blocks the workspace.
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

  const [before = '', after = ''] = t('aiChoice.changeLater', { settings: SETTINGS_SLOT }).split(SETTINGS_SLOT)

  return (
    <section className="agent-ai-choice" aria-labelledby={titleId} data-testid="agent-ai-choice">
      <div className="agent-ai-choice__intro">
        <h3 id={titleId} className="agent-ai-choice__title">{t('aiChoice.title')}</h3>
        <p className="agent-ai-choice__description">{t('aiChoice.description', { workspace: workspaceName })}</p>
      </div>

      <ul className="agent-ai-choice__options">
        <li className="agent-ai-choice__option">
          <span className="agent-ai-choice__icon is-primary" aria-hidden="true"><CloudIcon /></span>
          <div className="agent-ai-choice__copy">
            <span className="agent-ai-choice__name">{t('aiChoice.account.title')}</span>
            <span className="agent-ai-choice__note">{t('aiChoice.account.description')}</span>
            <Button size="sm" variant="primary"
              className="agent-ai-choice__action"
              onClick={() => void signIn()}
              disabled={kitionAccount.state.status === 'loading' || (busy && !connecting)}
              data-testid="agent-ai-choice-account"
            >
              {busy || connecting ? <LoaderCircleIcon className="size-4 animate-spin" aria-hidden="true" /> : null}
              {connecting ? t('aiChoice.account.cancel') : t('aiChoice.account.action')}
            </Button>
          </div>
        </li>

        <li className="agent-ai-choice__option">
          <span className="agent-ai-choice__icon" aria-hidden="true"><KeyRoundIcon /></span>
          <div className="agent-ai-choice__copy">
            <span className="agent-ai-choice__name">{t('aiChoice.apiKey.title')}</span>
            <span className="agent-ai-choice__note">{t('aiChoice.apiKey.description')}</span>
            <Button size="sm" variant="secondary"
              className="agent-ai-choice__action"
              onClick={onApiKey}
              data-testid="agent-ai-choice-api-key"
            >
              {t('aiChoice.apiKey.action')}
            </Button>
          </div>
        </li>

        {agents.length ? (
          <li className="agent-ai-choice__option">
            <span className="agent-ai-choice__icon" aria-hidden="true"><LaptopIcon /></span>
            <div className="agent-ai-choice__copy">
              <span className="agent-ai-choice__name">{t('aiChoice.agents.title')}</span>
              <span className="agent-ai-choice__note">{t('aiChoice.agents.description')}</span>
              <ul className="agent-ai-choice__agents" aria-label={t('aiChoice.agents.title')}>
                {agents.map((agent) => (
                  <li key={agent.id} className="agent-ai-choice__agent" data-testid={`agent-ai-choice-agent-${agent.id}`}>
                    <AgentMonogram id={agent.id} />
                    <span className="agent-ai-choice__agent-name">{agent.name}</span>
                    <span className={agent.installed ? 'agent-ai-choice__status is-installed' : 'agent-ai-choice__status'}>
                      {agent.installed ? t('aiChoice.agents.installed') : t('aiChoice.agents.notInstalled')}
                    </span>
                    {agent.installed ? (
                      <Button size="xs" variant="secondary"
                        aria-label={t('aiChoice.agents.useLabel', { agent: agent.name })}
                        onClick={() => chooseAgent(agent)}
                      >
                        {t('aiChoice.agents.use')}
                      </Button>
                    ) : agent.install_url ? (
                      <Button size="xs" variant="ghost"
                        aria-label={t('emptyState.localAgents.install', { agent: agent.name })}
                        onClick={() => onInstallAgent(agent)}
                      >
                        {t('aiChoice.agents.install')}
                      </Button>
                    ) : null}
                  </li>
                ))}
              </ul>
            </div>
          </li>
        ) : null}
      </ul>

      {error ? <p className="agent-ai-choice__error" role="alert">{error}</p> : null}

      <div className="agent-ai-choice__footer">
        <p className="agent-ai-choice__later">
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
