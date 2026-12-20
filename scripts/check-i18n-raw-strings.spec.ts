import { describe, expect, it } from 'vitest'
// @ts-expect-error: a plain Node script without type declarations.
import { compare, findRawStrings, isChecked, isVisibleText, scan } from './check-i18n-raw-strings.mjs'

const found = (file: string, source: string) => findRawStrings(file, source).map((item: { line: number; text: string }) => `${item.line}:${item.text}`)

describe('check-i18n-raw-strings', () => {
  it('finds text between tags and in the attributes a person reads or hears', () => {
    expect(found('src/app/A.tsx', [
      'export const A = ({ open, name }) => (',
      '  <button aria-label={open ? \'Close sidebar\' : \'Open sidebar\'} title={`Remove ${name}`} className="h-8 w-8">',
      '    Use',
      '    <input placeholder="Search templates" />',
      '  </button>',
      ')',
    ].join('\n'))).toEqual(['2:Close sidebar', '2:Open sidebar', '2:Remove', '3:Use', '4:Search templates'])
  })

  it('finds toasts, errors the workspace shows, menu rows and shortcut labels', () => {
    expect(found('src/features/a/b.ts', [
      "notify.persistentError(error, { label: 'Configure', onClick })",
      "setError(requestError?.message || 'Failed to rename')",
      "const items = [{ key: 'close', label: t('tabs.close'), shortcut: '⌘W' }]",
    ].join('\n'))).toEqual(['1:Configure', '2:Failed to rename', '3:⌘W'])
  })

  it('finds words a component returns or takes as a default', () => {
    expect(found('src/features/a/B.tsx', [
      "function when(value) { return value ? format(value) : 'Not synced yet' }",
      "export function Frame({ searchPlaceholder = 'Search templates' }) { return null }",
    ].join('\n'))).toEqual(['1:Not synced yet', '2:Search templates'])
  })

  it('leaves alone keys, values, class lists, names and words a call takes', () => {
    expect(found('src/features/a/B.tsx', [
      "export const B = ({ mode, kind }) => (",
      "  <div className=\"flex items-center\" title={t('composer.send')} aria-label={`createMenu.format.${kind}`}>",
      "    {mode === 'Edit mode' ? t('a.b') : null}",
      "    <span title=\"Kition Desktop\">{'·'}</span>",
      "    <a title=\"https://kition.ai\" />",
      "  </div>",
      ")",
      "console.warn('Could not name the menu bar')",
      "const prompt = buildPrompt('Read the current document before editing.')",
    ].join('\n'))).toEqual([])
  })

  it('checks the sources of src/app and src/features, not tests or other folders', () => {
    expect(isChecked('src/app/Shell.tsx')).toBe(true)
    expect(isChecked('src/features/agent/hooks/useWorkspaceAgent.ts')).toBe(true)
    for (const file of ['src/app/Shell.spec.tsx', 'src/features/a/b.test.ts', 'src/services/desktop.ts', 'src/i18n/index.ts', 'src/features/a/types.d.ts', 'src/app/styles.css']) {
      expect(isChecked(file), file).toBe(false)
    }
  })

  it('reads a key, a path or an identifier as no text', () => {
    for (const text of ['composer.placeholder', 'window:center', 'agent-ai-send', 'primary', '/documents', 'https://kition.ai', '42', '·', '']) {
      expect(isVisibleText(text), text).toBe(false)
    }
    for (const text of ['Send', 'Close sidebar', '⌘W', 'Chat #', '未命名']) {
      expect(isVisibleText(text), text).toBe(true)
    }
  })

  it('fails on a new string, and on a baseline entry that is gone', () => {
    expect(compare(['a.tsx: One', 'a.tsx: Two'], ['a.tsx: One', 'a.tsx: Old'])).toEqual({ added: ['a.tsx: Two'], fixed: ['a.tsx: Old'] })
  })

  it('finds nothing in the tree that tooling/i18n-raw-strings.baseline.json does not list', async () => {
    const { readFileSync } = await import('node:fs')
    const baseline = JSON.parse(readFileSync('tooling/i18n-raw-strings.baseline.json', 'utf8'))
    expect(compare(scan(), baseline)).toEqual({ added: [], fixed: [] })
  })
})
