import { describe, expect, it } from 'vitest'
import type { KitCommand } from '@/features/kits/public'
import { commandFamilies, commandParameters, matchingCommands, offeredCommands } from './kitCommandText'

function command(id: string, more: Partial<KitCommand> = {}): KitCommand {
  return { id, title: id, description: null, group: id.split('.')[0], mutates: true, enabled: true, menu: [], shortcut: null, ...more }
}
const ids = (commands: readonly KitCommand[]) => commands.map((each) => each.id)

describe('the commands of a kit', () => {
  it('leaves out what the program keeps from agents: a command, or a family but for one it opens', () => {
    const commands = ['file.export', 'file.save', 'effect.blur', 'effect.color.curves', 'effects.list', 'effect.open', 'edit.copy'].map((id) => command(id))
    expect(ids(offeredCommands(commands, { closed: ['file.export', 'effect.*', 'edit.copy'], open: ['effect.open'] })))
      .toEqual(['file.save', 'effects.list', 'effect.open'])
    expect(offeredCommands(commands, { closed: [], open: [] })).toEqual(commands)
  })

  it('finds a command by every word of its id, title, description or keywords', () => {
    const commands = [
      command('text.insert', { title: 'Insert text', description: 'Writes text at a place.' }),
      command('image.insert', { title: 'Insert picture', keywords: ['photo'] }),
    ]
    expect(ids(matchingCommands(commands, 'insert'))).toEqual(['text.insert', 'image.insert'])
    expect(ids(matchingCommands(commands, ' PHOTO insert '))).toEqual(['image.insert'])
    expect(ids(matchingCommands(commands, 'place'))).toEqual(['text.insert'])
    expect(matchingCommands(commands, 'photo place')).toEqual([])
  })

  it('groups them by family in the order of the kit', () => {
    const families = commandFamilies(['text.set', 'image.add', 'text.get'].map((id) => command(id)))
    expect(families.map(({ name, commands }) => [name, ids(commands)])).toEqual([['text', ['text.set', 'text.get']], ['image', ['image.add']]])
  })

  it('names what each parameter takes, the required ones first', () => {
    const paramsSchema = {
      type: 'object',
      required: ['id'],
      properties: {
        align: { type: 'string', enum: ['left', 'right'], description: 'Where it goes.' },
        sizes: { type: 'array', items: { type: 'number' } },
        value: { anyOf: [{ type: 'string' }, { type: 'null' }, { type: 'string' }] },
        id: { type: ['string', 'integer'] },
        kind: { const: 'text' },
        any: true,
      },
    }
    expect(commandParameters(command('text.set', { paramsSchema }))).toEqual([
      { name: 'id', type: 'string | integer', required: true, description: '' },
      { name: 'align', type: '"left" | "right"', required: false, description: 'Where it goes.' },
      { name: 'sizes', type: 'number[]', required: false, description: '' },
      { name: 'value', type: 'string | null', required: false, description: '' },
      { name: 'kind', type: '"text"', required: false, description: '' },
      { name: 'any', type: '', required: false, description: '' },
    ])
    expect(commandParameters(command('text.get'))).toEqual([])
  })
})
