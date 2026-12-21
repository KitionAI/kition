import { useCallback, useMemo, useState } from 'react'
import { isAgentProviderConfigurationError } from '@/features/agent/public'

type WorkspaceError = { message: string; fromAgent: boolean }

/**
 * The workspace's one error (shown as a toast) and where it came from. Only an error the Agent
 * reported may ask for a model: the words of a file's error (a file named `401.csv` that does
 * not open) never offer the model settings.
 */
export function useWorkspaceError() {
  const [state, setState] = useState<WorkspaceError>({ message: '', fromAgent: false })
  const report = useCallback((message: string, fromAgent: boolean) => setState((current) => (
    current.message === message && current.fromAgent === fromAgent ? current : { message, fromAgent }
  )), [])
  const setError = useCallback((message: string) => report(message, false), [report])
  const setAgentError = useCallback((message: string) => report(message, true), [report])
  const agentNeedsModelConfig = useMemo(
    () => state.fromAgent && isAgentProviderConfigurationError(state.message),
    [state],
  )
  return { error: state.message, setError, setAgentError, agentNeedsModelConfig }
}
