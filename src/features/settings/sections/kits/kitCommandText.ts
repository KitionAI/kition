import type { KitsProgramCommands } from '@/api/kits'
import type { KitCommand } from '@/features/kits/public'

/** The commands the kit's program offers: all but those it keeps from agents (`GET …/commands`). */
export function offeredCommands(commands: readonly KitCommand[], { closed, open }: KitsProgramCommands): KitCommand[] {
  const exact = new Set(closed)
  const opened = new Set(open)
  const families = closed.filter((key) => key.endsWith('.*')).map((key) => key.slice(0, -1))
  return commands.filter(({ id }) => opened.has(id) || !(exact.has(id) || families.some((family) => id.startsWith(family))))
}

/** The commands whose id, title or description hold every word of `query`. */
export function matchingCommands(commands: readonly KitCommand[], query: string): KitCommand[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
  return commands.filter((command) => {
    const text = [command.id, command.title, command.description, ...(command.keywords ?? [])].join(' ').toLowerCase()
    return words.every((word) => text.includes(word))
  })
}

/** The commands by family (the id's first segment), in the kit's order. */
export function commandFamilies(commands: readonly KitCommand[]): { name: string; commands: KitCommand[] }[] {
  const families = new Map<string, KitCommand[]>()
  for (const command of commands) {
    const family = families.get(command.group)
    if (family) family.push(command)
    else families.set(command.group, [command])
  }
  return [...families].map(([name, members]) => ({ name, commands: members }))
}

type Schema = Record<string, unknown>

function isSchema(value: unknown): value is Schema {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** What a JSON Schema takes, in a few words: `string`, `number[]`, `"left" | "right"`. */
function typeOf(schema: unknown): string {
  if (!isSchema(schema)) return ''
  if ('const' in schema) return JSON.stringify(schema.const)
  if (Array.isArray(schema.enum)) return schema.enum.map((value) => JSON.stringify(value)).join(' | ')
  const either = schema.oneOf ?? schema.anyOf
  if (Array.isArray(either)) return [...new Set(either.map(typeOf).filter(Boolean))].join(' | ')
  if (schema.type === 'array') return `${typeOf(schema.items) || 'any'}[]`
  if (Array.isArray(schema.type)) return schema.type.join(' | ')
  return typeof schema.type === 'string' ? schema.type : ''
}

export type CommandParameter = { name: string; type: string; required: boolean; description: string }

/** A command's parameters, the required ones first. */
export function commandParameters(command: KitCommand): CommandParameter[] {
  const schema = command.paramsSchema
  if (!isSchema(schema) || !isSchema(schema.properties)) return []
  const required = new Set(Array.isArray(schema.required) ? schema.required : [])
  return Object.entries(schema.properties)
    .map(([name, value]) => ({
      name,
      type: typeOf(value),
      required: required.has(name),
      description: isSchema(value) && typeof value.description === 'string' ? value.description : '',
    }))
    .sort((a, b) => Number(b.required) - Number(a.required))
}
