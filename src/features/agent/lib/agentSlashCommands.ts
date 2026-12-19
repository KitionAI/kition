/** The composer's slash commands, typed as the whole message: `/new`, `/history`, ... */
export type AgentSlashCommandId = 'new' | 'history' | 'model' | 'draft' | 'compare' | 'help'

const ALL_COMMANDS: readonly AgentSlashCommandId[] = ['new', 'history', 'model', 'draft', 'compare', 'help']

/** What a slash command needs that not every chat has. */
export type AgentSlashCommandContext = {
  /** The agent can edit a draft of a kit document (`/draft`): Kition Agent can, an agent on this computer cannot. */
  draftMode: boolean
  /** The agent has models to choose from (`/model`). */
  models: boolean
}

/** The text after `/` while the whole message is a slash command being typed; null otherwise. */
export function findAgentSlashQuery(draft: string): string | null {
  const match = /^\/([a-z]*)$/i.exec(draft)
  return match ? match[1].toLowerCase() : null
}

/** The commands this chat offers whose name starts with `query`. */
export function matchAgentSlashCommands(query: string, context: AgentSlashCommandContext): AgentSlashCommandId[] {
  const needle = query.toLowerCase()
  return ALL_COMMANDS.filter((id) => {
    if (id === 'draft' && !context.draftMode) return false
    if (id === 'model' && !context.models) return false
    return id.startsWith(needle)
  })
}
