/**
 * Locks in the per-pane empty-state mapping and the i18n key-path
 * contract. Without this, a rename of a suggestion key in agent.json or in
 * the source map would silently regress to the document fallback.
 */
import { describe, expect, it } from 'vitest'

import enUS from '@/i18n/locales/en-US/agent.json'
import esES from '@/i18n/locales/es-ES/agent.json'
import frFR from '@/i18n/locales/fr-FR/agent.json'
import ptBR from '@/i18n/locales/pt-BR/agent.json'
import ruRU from '@/i18n/locales/ru-RU/agent.json'
import zhCN from '@/i18n/locales/zh-CN/agent.json'
import shipped from '../../../../kits/kits.lock.json'

import {
  type AgentPaneContext,
  EMPTY_DOCUMENT_BYTES,
  LONG_DOCUMENT_BYTES,
  PANE_SUGGESTIONS,
  STARTER_COUNT,
  WORKSPACE_SUGGESTIONS,
  agentEmptyState,
  emptyStateForPane,
} from './paneEmptyState'

const PANES: AgentPaneContext[] = [
  'document',
  'gallery',
]

describe('PANE_SUGGESTIONS', () => {
  it('covers every pane the panel can render', () => {
    for (const pane of PANES) {
      expect(PANE_SUGGESTIONS[pane], `missing suggestion set for ${pane}`).toBeDefined()
    }
  })

  it('gives each pane exactly three suggestion cards so the empty-state grid stays balanced', () => {
    for (const pane of PANES) {
      expect(PANE_SUGGESTIONS[pane], `pane ${pane}`).toHaveLength(3)
    }
  })

  it('suggestion keys map one-to-one to agent.json en-US emptyState entries', () => {
    for (const pane of PANES) {
      const json = (enUS as any).emptyState?.[pane]
      expect(json, `emptyState.${pane} missing in en-US`).toBeDefined()
      expect(typeof json.description, `emptyState.${pane}.description`).toBe('string')
      const starterEntries = json.suggestions ?? {}
      for (const key of PANE_SUGGESTIONS[pane]) {
        const card = starterEntries[key]
        expect(card, `emptyState.${pane}.suggestions.${key} missing in en-US`).toBeDefined()
        expect(typeof card.label, `${pane}.${key}.label`).toBe('string')
        expect(typeof card.change, `${pane}.${key}.change`).toBe('string')
        expect(card.label.length, `${pane}.${key}.label not empty`).toBeGreaterThan(0)
        expect(card.change.length, `${pane}.${key}.change not empty`).toBeGreaterThan(0)
      }
    }
  })

  // Galleries can hold images OR videos (WorkspaceMediaKind = 'images' |

  // as a bug when the user is on a videos gallery. Lock in
  // media-neutral phrasing for the gallery pane only — other panes are
  // free to use document/table/etc. terminology where appropriate.
  it('gallery copy stays media-agnostic so videos galleries don\'t read like a bug', () => {
    const gallery = (enUS as any).emptyState.gallery
    const blob = JSON.stringify(gallery)
    for (const re of [/\bimage(s)?\b/i, /\bphoto(s)?\b/i]) {
      expect(re.test(blob), `gallery copy still contains media-specific wording (${re}): ${blob}`).toBe(false)
    }
  })

  // The 'Configure a model' CTA replaces the suggestion grid when the
  // user has no text model configured (iter 22). Without this key in
  // both locales the panel would render the i18n key path verbatim —
  // a 'emptyState.needsModelConfig.label'-shaped button. Locking it in
  // here means a translation drop / rename fails the spec instead of
  // shipping a broken empty state.
  it('needsModelConfig CTA label exists in the default locale', () => {
    const label = (enUS as any).emptyState?.needsModelConfig?.label
    expect(typeof label, 'en-US emptyState.needsModelConfig.label type').toBe('string')
    expect(label.length, 'en-US emptyState.needsModelConfig.label not empty').toBeGreaterThan(0)
    expect(label, 'en-US CTA label leaked i18n key').not.toContain('.')
  })
})

describe('emptyStateForPane', () => {
  it('resolves description + every suggestion through the t() callable using the expected key paths', () => {
    const calls: string[] = []
    const t = (key: string) => {
      calls.push(key)
      return `RESOLVED:${key}`
    }
    const cfg = emptyStateForPane('gallery', t)
    expect(cfg.description).toBe('RESOLVED:emptyState.gallery.description')
    expect(cfg.suggestions).toHaveLength(3)
    expect(cfg.suggestions.map((s) => s.label)).toEqual([
      'RESOLVED:emptyState.gallery.suggestions.describeEach.label',
      'RESOLVED:emptyState.gallery.suggestions.groupByTopic.label',
      'RESOLVED:emptyState.gallery.suggestions.pickHero.label',
    ])
    expect(cfg.suggestions.map((s) => s.change)).toEqual([
      'RESOLVED:emptyState.gallery.suggestions.describeEach.change',
      'RESOLVED:emptyState.gallery.suggestions.groupByTopic.change',
      'RESOLVED:emptyState.gallery.suggestions.pickHero.change',
    ])
    // A starter puts its own text in the composer.
    expect(cfg.suggestions.map((s) => s.prompt)).toEqual(cfg.suggestions.map((s) => s.label))
    expect(calls).toContain('emptyState.gallery.description')
  })

  it('falls back to the document suggestion set for unknown pane strings', () => {
    const t = (key: string) => key
    const cfg = emptyStateForPane('unknown-pane' as AgentPaneContext, t)
    // The document pane has 3 suggestions, and unknown panes should
    // borrow those keys (not the gallery's).
    expect(cfg.suggestions).toHaveLength(3)
    // The keys themselves come from PANE_SUGGESTIONS.document — they are
    // requested under the unknown pane's namespace (so a refactor that
    // shifts the fallback to a different namespace gets noticed here).
    expect(cfg.suggestions[0].label).toBe('emptyState.unknown-pane.suggestions.summarize.label')
  })

  it('produces a distinct suggestion set for each pane (no accidental shadowing)', () => {
    const t = (key: string) => key
    const labelSets = PANES.map((pane) =>
      emptyStateForPane(pane, t)
        .suggestions.map((s) => s.label)
        .join('|'),
    )
    expect(new Set(labelSets).size).toBe(PANES.length)
  })
})

const LOCALES = { 'en-US': enUS, 'zh-CN': zhCN, 'es-ES': esES, 'fr-FR': frFR, 'pt-BR': ptBR, 'ru-RU': ruRU } as Record<string, any>
const KITS = Object.keys(shipped).filter((name) => /^[a-z][a-z0-9-]*$/.test(name))

type Card = { label?: unknown; change?: unknown }

function expectCard(card: Card | undefined, where: string) {
  expect(card, `${where} missing`).toBeDefined()
  for (const line of ['label', 'change'] as const) {
    const text = card?.[line]
    expect(typeof text, `${where}.${line}`).toBe('string')
    expect((text as string).trim().length, `${where}.${line} empty`).toBeGreaterThan(0)
    expect(text, `${where}.${line} leaks an i18n key`).not.toMatch(/^emptyState\./)
  }
}

// The gate of kition.agent.empty-state: every kit Kition ships has its three starters, each with
// its text and what it will change, in every locale, under the same keys as en-US.
describe('kit starters', () => {
  it('ships at least the sixteen kits', () => {
    expect(KITS.length).toBeGreaterThanOrEqual(16)
  })

  it.each(KITS)('kit %s has three localized starters in every locale', (kit) => {
    const keys = Object.keys(enUS.emptyState.kits[kit as keyof typeof enUS.emptyState.kits] ?? {})
    expect(keys, `en-US emptyState.kits.${kit}`).toHaveLength(STARTER_COUNT)
    for (const [locale, resource] of Object.entries(LOCALES)) {
      const starters = resource.emptyState?.kits?.[kit] as Record<string, Card> | undefined
      expect(Object.keys(starters ?? {}), `${locale} emptyState.kits.${kit} keys`).toEqual(keys)
      for (const key of keys) expectCard(starters?.[key], `${locale} emptyState.kits.${kit}.${key}`)
    }
  })

  it('has the workspace, pane and document-state starters, the titles and the local-agents line in every locale', () => {
    for (const [locale, resource] of Object.entries(LOCALES)) {
      const emptyState = resource.emptyState
      for (const key of WORKSPACE_SUGGESTIONS) expectCard(emptyState.workspace?.suggestions?.[key], `${locale} workspace.${key}`)
      for (const [pane, keys] of Object.entries(PANE_SUGGESTIONS)) {
        for (const key of keys) expectCard(emptyState[pane]?.suggestions?.[key], `${locale} ${pane}.${key}`)
      }
      for (const key of ['outline', 'summarize']) expectCard(emptyState.state?.[key], `${locale} state.${key}`)
      expect(emptyState.title.document, `${locale} title.document`).toMatch(/\{\{document\}\}/)
      expect(emptyState.title.document, `${locale} title.document`).toMatch(/\{\{agent\}\}/)
      expect(emptyState.title.workspace, `${locale} title.workspace`).toMatch(/\{\{agent\}\}/)
      expect(emptyState.localAgents.line, `${locale} localAgents.line`).toMatch(/\{\{agents\}\}/)
      expect(emptyState.localAgents.install, `${locale} localAgents.install`).toMatch(/\{\{agent\}\}/)
    }
  })
})

describe('agentEmptyState', () => {
  const t = (key: string) => key
  const labels = (config: ReturnType<typeof agentEmptyState>) => config.suggestions.map((each) => each.label)

  it('offers the workspace starters when no document is open', () => {
    const config = agentEmptyState({ pane: 'document', document: null }, t)
    expect(config.description).toBe('emptyState.workspace.description')
    expect(labels(config)).toEqual(WORKSPACE_SUGGESTIONS.map((key) => `emptyState.workspace.suggestions.${key}.label`))
  })

  it("offers the open document's kit's starters, with the kit's icon", () => {
    const config = agentEmptyState({ pane: 'document', document: { kit: 'sheet', kitStarterKeys: ['a', 'b', 'c'], text: false } }, t)
    expect(config.description).toBe('emptyState.document.description')
    expect(labels(config)).toEqual(['a', 'b', 'c'].map((key) => `emptyState.kits.sheet.${key}.label`))
    expect(config.suggestions.map((each) => each.change)).toEqual(['a', 'b', 'c'].map((key) => `emptyState.kits.sheet.${key}.change`))
    expect(config.suggestions.every((each) => each.kit === 'sheet')).toBe(true)
  })

  it('offers the generic document starters for a document no kit opens, or a kit with no starters', () => {
    const generic = PANE_SUGGESTIONS.document.map((key) => `emptyState.document.suggestions.${key}.label`)
    expect(labels(agentEmptyState({ pane: 'document', document: { text: true } }, t))).toEqual(generic)
    expect(labels(agentEmptyState({ pane: 'document', document: { kit: 'new', kitStarterKeys: [], text: false } }, t))).toEqual(generic)
  })

  it('puts "Start from an outline" first for an empty text document', () => {
    const config = agentEmptyState({ pane: 'document', document: { kit: 'note', kitStarterKeys: ['a', 'b', 'c'], size: EMPTY_DOCUMENT_BYTES, text: true } }, t)
    expect(labels(config)).toEqual(['emptyState.state.outline.label', 'emptyState.kits.note.a.label', 'emptyState.kits.note.b.label'])
    expect(config.suggestions[0].kit).toBeUndefined()
  })

  it('puts "Summarize" first for a long text document', () => {
    const config = agentEmptyState({ pane: 'document', document: { kit: 'note', kitStarterKeys: ['a', 'b', 'c'], size: LONG_DOCUMENT_BYTES, text: true } }, t)
    expect(labels(config)).toEqual(['emptyState.state.summarize.label', 'emptyState.kits.note.a.label', 'emptyState.kits.note.b.label'])
  })

  it('adds no document-state starter in between, without a size, or for a file that is not text', () => {
    const keys = ['a', 'b', 'c']
    const kitLabels = keys.map((key) => `emptyState.kits.note.${key}.label`)
    expect(labels(agentEmptyState({ pane: 'document', document: { kit: 'note', kitStarterKeys: keys, size: 2_000, text: true } }, t))).toEqual(kitLabels)
    expect(labels(agentEmptyState({ pane: 'document', document: { kit: 'note', kitStarterKeys: keys, text: true } }, t))).toEqual(kitLabels)
    expect(labels(agentEmptyState({ pane: 'document', document: { kit: 'note', kitStarterKeys: keys, size: 0, text: false } }, t))).toEqual(kitLabels)
  })

  it('shows the same starter once when the document state repeats a generic one', () => {
    const translate = (key: string) => key.endsWith('summarize.label') ? 'Summarize this document' : key
    const config = agentEmptyState({ pane: 'document', document: { size: LONG_DOCUMENT_BYTES, text: true } }, translate)
    expect(labels(config).filter((label) => label === 'Summarize this document')).toHaveLength(1)
    expect(config.suggestions).toHaveLength(STARTER_COUNT)
  })

  it("offers the gallery's starters next to a gallery, whatever the document", () => {
    const config = agentEmptyState({ pane: 'gallery', document: { kit: 'note', kitStarterKeys: ['a'], text: true } }, t)
    expect(labels(config)).toEqual(emptyStateForPane('gallery', t).suggestions.map((each) => each.label))
  })
})
