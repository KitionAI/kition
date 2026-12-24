import { useEffect, useState } from 'react'
import { CheckIcon as Check, CopyIcon as Copy, LoaderCircleIcon as LoaderCircle } from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import { checkAgent, listAgents, type AgentId, type AgentStatus } from '@/api/agent'
import type { AgentAgentsCheck } from '@/api/generated/agent-agents'
import type { AgentKitEditMode } from '@/api/agentTypes'
import { AgentLogo, setAgentKitEditMode, useAgentKitEditMode } from '@/features/agent/public'
import { useTranslation } from '@/i18n'
import { openExternalURL } from '@/services/desktop'
import { SettingsGroup, SettingsPage } from '@/features/settings/ui/SettingsPage'
import { SettingsRow } from '@/features/settings/ui/SettingsRow'
import { SegmentedRow, SelectRow } from '@/features/settings/ui/rows'
import { useSettingsStore } from '@/features/settings/ui/useSettingsStore'

type Checks = Partial<Record<AgentId, AgentAgentsCheck | 'checking'>>

/**
 * Settings › Local agents: which agent new conversations start with (kept in the desktop
 * settings), how an agent edits kit documents, and the agents installed on this computer, each
 * with a connection check (no model request) and how to sign in. Kition never signs in for them:
 * each agent keeps its own sign-in.
 */
export function LocalAgentsSection() {
  const { t } = useTranslation('settings')
  const { t: tAgent } = useTranslation('agent')
  const store = useSettingsStore()
  const kitEditMode = useAgentKitEditMode()
  const [agents, setAgents] = useState<AgentStatus[] | null>(null)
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
    store.apply('agents.defaultAgent', (current) => ({ ...current, agents: { ...current.agents, defaultAgent: id } }))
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

  const choices = installed.length ? installed : [{ id: 'kition' as AgentId, name: 'Kition Agent' }]

  return (
    <SettingsPage title={t('agents.paneTitle')} description={t('agents.paneDescription')} savedAt={store.savedAt}>
      <SettingsGroup>
        <SelectRow<AgentId>
          settingKey="agents.defaultAgent"
          title={t('agents.default')}
          description={t('agents.defaultDescription')}
          value={store.settings.agents.defaultAgent}
          options={choices.map((agent) => ({ value: agent.id, label: agent.name }))}
          onChange={choose}
          defaultValue="kition"
          error={store.errorOf('agents.defaultAgent')}
          testId="settings-default-agent"
        />
        <SegmentedRow<AgentKitEditMode>
          settingKey="agents.kitEditMode"
          title={tAgent('kitEditMode.label')}
          description={t('agents.kitEditModeDescription')}
          value={kitEditMode}
          segments={[
            { value: 'live', label: tAgent('kitEditMode.live') },
            { value: 'draft', label: tAgent('kitEditMode.draft') },
          ]}
          onChange={setAgentKitEditMode}
          defaultValue="live"
        />
      </SettingsGroup>
      {agents !== null && !local.length ? null : (
        <SettingsGroup title={t('agents.section')} description={t('agents.sectionDescription')}>
          {agents === null ? (
            <p className="px-1 py-3 text-sm text-muted-foreground"><LoaderCircle className="size-4 animate-spin" /></p>
          ) : null}
          {local.map((agent) => {
            const check = checks[agent.id]
            return (
              <SettingsRow
                key={agent.id}
                title={agent.name}
                icon={<AgentLogo id={agent.id} />}
                description={[
                  t(`agents.kind.${agent.kind}`),
                  agent.installed ? agent.path : t('agents.notInstalled'),
                ].filter(Boolean).join(' · ')}
              >
                <div className="settings-agent-actions" data-testid={`settings-agent-${agent.id}`}>
                  {agent.installed ? (
                    <>
                      {agent.sign_in ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          title={t('agents.signInTitle', { command: agent.sign_in })}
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
                        {t('agents.check')}
                      </Button>
                    </>
                  ) : (
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => { if (agent.install_url) void openExternalURL(agent.install_url) }}
                    >
                      {t('agents.install')}
                    </Button>
                  )}
                  {check && check !== 'checking' ? (
                    <p
                      className={check.ok ? 'settings-agent-result is-ok' : 'settings-agent-result is-failed'}
                      data-testid={`settings-agent-result-${agent.id}`}
                    >
                      {check.ok
                        ? t('agents.ready', {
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
        </SettingsGroup>
      )}
    </SettingsPage>
  )
}
