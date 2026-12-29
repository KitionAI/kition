import { lazy } from 'react'
// AI Chat's styles, in this order: the panel, what a reply holds, the composer.
import './agent.css'
import './agentContent.css'
import './agentComposer.css'

/**
 * Public entry of the agent feature for other features. Import from here,
 * never from internal modules (enforced by tooling/dependency-cruiser.cjs).
 */
export {
  buildAgentTurnContext,
  type AgentTurnContext,
} from './lib/agentTurnContext'
export { appendAgentLocalSource, extractAgentLocalPathReference } from './lib/agentLocalSources'
export { isAgentProviderConfigurationError } from './lib/agentConfig'
export { useWorkspaceAgent } from './hooks/useWorkspaceAgent'
export { isTerminalAgent, sessionAgentId } from './lib/agentDefault'
export { AgentLogo } from './components/AgentLogo'
export { AgentPicker } from './components/AgentPicker'
export { useAgentChatIndex, type AgentChatIndex } from './hooks/useAgentChatIndex'
export { matchAgentChat, type AgentChatHighlight, type AgentChatMatch } from './lib/agentChatIndex'
export { emptyAgentSessionView } from './lib/agentSessionView'
export { agentSessionChanges } from './lib/agentTurnChanges'
export { agentCreditsOf } from './lib/agentCredits'
export { setAgentKitEditMode, useAgentKitEditMode } from './lib/agentKitEditMode'
export { askAiChoiceAgain, useAiChoice } from './hooks/useAiChoice'
export { focusAgentComposer } from './lib/composerFocus'

/** An agent's own command line (Claude Code, Codex), loaded with xterm.js only when a session shows it. */
export const AgentTerminalPanel = lazy(() =>
  import('./components/AgentTerminalPanel').then((module) => ({ default: module.AgentTerminalPanel })),
)
