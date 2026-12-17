/**
 * Public entry of the agent feature for other features. Import from here,
 * never from internal modules (enforced by tooling/dependency-cruiser.cjs).
 */
export {
  buildAgentTurnContext,
  type AgentTurnContext,
} from './lib/agentTurnContext'
export { appendAgentLocalSource, extractAgentLocalPathReference } from './lib/agentLocalSources'
export { isTerminalAgent, sessionAgentId, useWorkspaceAgent } from './hooks/useWorkspaceAgent'
export { AgentPicker } from './components/AgentPicker'
export { emptyAgentSessionView } from './lib/agentSessionView'
export { readDefaultAgent, writeDefaultAgent } from './lib/agentDefault'
export { AgentMonogram } from './components/AgentPicker'
