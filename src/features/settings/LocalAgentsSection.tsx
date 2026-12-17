import { useEffect, useState } from 'react'
import { CheckIcon as Check, CopyIcon as Copy, LoaderCircleIcon as LoaderCircle } from '@kition/tessera/icons/react'
import { Button, Select } from '@kition/tessera/ui'
import { checkAgent, listAgents, type AgentId, type AgentStatus } from '@/api/agent'
import type { AgentAgentsCheck } from '@/api/generated/agent-agents'
import { readDefaultAgent, writeDefaultAgent } from '@/features/agent/public'
import { SettingsRow, SettingsSection } from '@/features/settings/primitives'
import { useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'

type Checks = Partial<Record<AgentId, AgentAgentsCheck | 'checking'>>

/**
 * Settings > AI Providers > Agents: which agent new conversations start
 * with, and the agents installed on this computer, each with a connection
 * check (no model request) and how to sign in. Kition never signs in for
 * them: each agent keeps its own sign-in.
 */
export function LocalAgentsSection() {
  const { t } = useTranslation('settings')
  const [agents, setAgents] = useState<AgentStatus[] | null>(null)
  const [defaultAgent, setDefaultAgent] = useState<AgentId>(readDefaultAgent)
  const [checks, setChecks] = useState<Checks>({})
  const [copied, setCopied] = useState<AgentId | null>(null)

  useEffect(() => {
    let live = true
    listAgents()
      .then((response) => { if (live) setAgents(response.items || []) })
      .catch(() => { if (live) setAgents([]) })
    return () => { live = false }
  }, [])

  const choose = (id: AgentId) => {
    setDefaultAgent(id)
    writeDefaultAgent(id)
  }

  const runCheck = async (id: AgentId) => {
    setChecks((current) => ({ ...current, [id]: 'checking' }))
    try {
      const result = await checkAgent(id)
      setChecks((current) => ({ ...current, [id]: result }))
    } catch (error) {
      setChecks((current) => ({
        ...current,
        [id]: { ok: false, elapsed_ms: 0, message: error instanceof Error ? error.message : String(error) },
      }))
    }
  }

  const copySignIn = (agent: AgentStatus) => {
    if (!agent.sign_in) return
    void navigator.clipboard?.writeText(agent.sign_in)
    setCopied(agent.id)
  }

  const installed = (agents ?? []).filter((agent) => agent.installed)
  const local = (agents ?? []).filter((agent) => agent.kind !== 'builtin')

  return (
    <SettingsSection title={t('models.agents.section')} description={t('models.agents.sectionDescription')}>
      <SettingsRow title={t('models.agents.default')} description={t('models.agents.defaultDescription')}>
        <Select size="lg"
          className="settings-select w-full max-w-[220px]"
          value={defaultAgent}
          onChange={(event) => choose(event.target.value as AgentId)}
          aria-label={t('models.agents.default')}
          data-testid="settings-default-agent"
        >
          {(installed.length ? installed : [{ id: 'kition' as AgentId, name: 'Kition Agent' }]).map((agent) => (
            <option key={agent.id} value={agent.id}>{agent.name}</option>
          ))}
        </Select>
      </SettingsRow>
      {agents === null ? (
        <p className="px-1 py-3 text-sm text-muted-foreground"><LoaderCircle className="size-4 animate-spin" /></p>
      ) : null}
      {local.map((agent) => {
        const check = checks[agent.id]
        return (
          <SettingsRow
            key={agent.id}
            title={agent.name}
            description={[
              t(`models.agents.kind.${agent.kind}`),
              agent.installed ? agent.path : t('models.agents.notInstalled'),
            ].filter(Boolean).join(' · ')}
          >
            <div className="settings-agent-actions" data-testid={`settings-agent-${agent.id}`}>
              {agent.installed ? (
                <>
                  {agent.sign_in ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      title={t('models.agents.signInTitle', { command: agent.sign_in })}
                      onClick={() => copySignIn(agent)}
                    >
                      {copied === agent.id ? <Check className="size-4" /> : <Copy className="size-4" />}
                      <code>{agent.sign_in}</code>
                    </Button>
                  ) : null}
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={check === 'checking'}
                    onClick={() => void runCheck(agent.id)}
                    data-testid={`settings-agent-check-${agent.id}`}
                  >
                    {check === 'checking' ? <LoaderCircle className="size-4 animate-spin" /> : null}
                    {t('models.agents.check')}
                  </Button>
                </>
              ) : (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => { if (agent.install_url) void openExternalURL(agent.install_url) }}
                >
                  {t('models.agents.install')}
                </Button>
              )}
              {check && check !== 'checking' ? (
                <p
                  className={check.ok ? 'settings-agent-result is-ok' : 'settings-agent-result is-failed'}
                  data-testid={`settings-agent-result-${agent.id}`}
                >
                  {check.ok
                    ? t('models.agents.ready', {
                      detail: check.model || check.version || '',
                      seconds: (check.elapsed_ms / 1000).toFixed(1),
                    })
                    : check.message}
                </p>
              ) : null}
            </div>
          </SettingsRow>
        )
      })}
    </SettingsSection>
  )
}
