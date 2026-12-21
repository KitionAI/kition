import { describe, expect, it } from 'vitest'
// @ts-expect-error: a plain Node script without type declarations.
import { compare, findRawStrings, isChecked, isShownText, isVisibleText, scan } from './check-i18n-raw-strings.mjs'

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

  it('finds text between tags and in visible attributes even when it looks like a key or an identifier', () => {
    expect(found('src/features/a/C.tsx', [
      'export const C = () => (',
      '  <form>',
      '    <span>Loading...</span>',
      '    <p>Saved.</p>',
      '    <label>Email:</label>',
      '    <input placeholder="Search..." />',
      '    <button>cancel</button>',
      '    <ConfirmButton confirmLabel="Delete" emptyText="none" message="Done." />',
      '  </form>',
      ')',
    ].join('\n'))).toEqual(['3:Loading...', '4:Saved.', '5:Email:', '6:Search...', '7:cancel', '8:Delete', '8:none', '8:Done.'])
  })

  it('finds what toasts and confirmations show, and dialog titles', () => {
    expect(found('src/features/a/d.ts', [
      "notify.error('Failed.')",
      "toast('Copied')",
      "toastError('failed')",
      "if (window.confirm('Delete this file?')) remove()",
      "if (!confirm('Discard changes?')) return",
      "await confirm({ message: 'Move it to the Trash?', confirmLabel: 'Move' })",
      "await pick({ purpose: 'Save As', mode: 'save' })",
    ].join('\n'))).toEqual(['1:Failed.', '2:Copied', '3:failed', '4:Delete this file?', '5:Discard changes?', '6:Move it to the Trash?', '6:Move', '7:Save As'])
  })

  it('finds the options of a confirmation or a toast even when they look like a key, and the errors any error setter shows', () => {
    expect(found('src/features/a/h.ts', [
      "await confirm({ message: 'delete', confirmLabel: 'cancel', variant: 'danger' })",
      "notify.error(error, { description: 'retry', id: 'save-error' })",
      "setAgentError('Failed to connect')",
      "props.onSaveError(saving ? 'busy' : 'Could not save')",
      "setError(t('errors.failed'))",
      "setAgentError(null)",
    ].join('\n'))).toEqual(['1:delete', '1:cancel', '2:retry', '3:Failed to connect', '4:busy', '4:Could not save'])
  })

  it('finds one word a component passes on as text, and amounts with a unit', () => {
    expect(found('src/features/a/E.tsx', [
      "const label = busy ? 'Stop' : 'Send'",
      "function size(bytes) { return bytes > 0 ? `${bytes / 1024} KB` : '0 KB' }",
      "const speed = `${rate} MB/s`",
    ].join('\n'))).toEqual(['1:Stop', '1:Send', '2:0 KB', '2:0 KB', '3:0 MB/s'])
  })

  it('finds words a component returns or takes as a default', () => {
    expect(found('src/features/a/B.tsx', [
      "function when(value) { return value ? format(value) : 'Not synced yet' }",
      "export function Frame({ searchPlaceholder = 'Search templates' }) { return null }",
    ].join('\n'))).toEqual(['1:Not synced yet', '2:Search templates'])
  })

  it('finds words in a template with values a component returns or shows', () => {
    expect(found('src/features/a/F.tsx', [
      'function reference(session) { return session.title || `Chat #${session.id}` }',
      'const summary = `${done} of ${total} rows`',
      'export const F = ({ name }) => <span>{`Hello ${name}`}</span>',
    ].join('\n'))).toEqual(['1:Chat #', '2:of rows', '3:Hello'])
  })

  it('finds the states of a toast promise, also those a function returns', () => {
    expect(found('src/features/a/g.ts', [
      "notify.promise(p, { loading: 'Loading...', success: 'Saved.', error: 'Failed.' })",
      "toast.promise(p, { loading: 'Saving', success: (n) => `Saved ${n} files`, error: (e) => { return 'Could not save' } })",
      "notify.success(t('saved'), { id: 'save-toast', duration: 4000 })",
    ].join('\n'))).toEqual(['1:Loading...', '1:Saved.', '1:Failed.', '2:Saving', '2:Saved files', '2:Could not save'])
  })

  it('leaves alone keys, values, class lists, names and words a call takes', () => {
    expect(found('src/features/a/B.tsx', [
      "export const B = ({ mode, kind }) => (",
      "  <div className=\"flex items-center\" title={t('composer.send')} data-key={`createMenu.format.${kind}`}>",
      "    {mode === 'Edit mode' ? t('a.b') : null}",
      "    <span title=\"Kition Desktop\">{'·'}</span>",
      "    <a title=\"https://kition.ai\" />",
      "  </div>",
      ")",
      "console.warn('Could not name the menu bar')",
      "const prompt = buildPrompt('Read the current document before editing.')",
      "const create = { label: `createMenu.format.${kind}`, title: 'menu.file' }",
      "if (event.key === 'Enter' || ['Escape', 'Tab'].includes(event.key)) close()",
      "const badge = { codex: 'Cx', grok: 'Gk' }",
      "const width = `${size}px`",
      "const contact = `${SUPPORT_URL}?subject=Kition%20Support`",
      "const classes = `flex ${open ? 'gap-2' : ''}`",
      "const key = `agentTabs.${kind}`",
      "const path = `${root}/${name}.md`",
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
    for (const text of ['Send', 'Close sidebar', '⌘W', 'Chat #', '未命名', 'Saved.', 'Loading...', 'Email:']) {
      expect(isVisibleText(text), text).toBe(true)
    }
  })

  it('reads every word shown as it is as text, but not a name or an address', () => {
    for (const text of ['cancel', 'Loading...', 'menu.file', '/s']) {
      expect(isShownText(text), text).toBe(true)
    }
    for (const text of ['Kition', 'https://kition.ai', '42', '·', '']) {
      expect(isShownText(text), text).toBe(false)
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
