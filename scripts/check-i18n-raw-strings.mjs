#!/usr/bin/env node
/**
 * Fails on English text written straight into the interface instead of the locale files
 * (src/i18n/locales/<locale>/*.json, read through `t`).
 *
 * It reads every source file of src/app and src/features (not tests) and finds:
 * - text between JSX tags (`<span>Close</span>`);
 * - a string in a visible JSX attribute (`aria-label`, `title`, `placeholder`, `alt`, `label`, ...),
 *   also inside its expression (`aria-label={open ? 'Close' : 'Open'}`);
 * - a string in a visible object member (`label: 'Close'`, `shortcut: '⌘W'`);
 * - a string passed to `notify` (the toasts) or to an error setter the workspace shows as a toast;
 * - in a component file (`.tsx`), any other string that reads as words (`return 'Not synced yet'`,
 *   `placeholder = 'Search templates'`), outside calls and comparisons.
 * A string passed to a call (a translation key such as `t('composer.send')`) is not text.
 *
 * tooling/i18n-raw-strings.baseline.json lists the strings that were there when the check began,
 * as `<file>: <text>`. It may only shrink:
 *
 *   node scripts/check-i18n-raw-strings.mjs           # fail on a string that is not in the baseline
 *   node scripts/check-i18n-raw-strings.mjs --shrink  # drop baseline entries that are gone
 */
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'

const repositoryDir = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const baselinePath = resolve(repositoryDir, 'tooling/i18n-raw-strings.baseline.json')
const ROOTS = ['src/app', 'src/features']

/** JSX attributes a person reads or hears. */
const VISIBLE_ATTRIBUTES = new Set([
  'alt',
  'aria-description',
  'aria-label',
  'aria-placeholder',
  'aria-roledescription',
  'aria-valuetext',
  'description',
  'emptyText',
  'label',
  'placeholder',
  'title',
  'tooltip',
])

/** Object members a person reads: a menu row's label, a command's title, a shortcut's keys. */
const VISIBLE_MEMBERS = new Set(['ariaLabel', 'description', 'label', 'placeholder', 'shortcut', 'title', 'tooltip'])

/** Names a person reads as they are in every language. */
const PROPER_NAMES = new Set([
  'Kition', 'Kition Account', 'Kition Agent', 'Kition Desktop', 'Kition SDK', 'GitHub', 'Discord', 'Reddit',
  'Fira Code', 'JetBrains Mono',
])

/** Words a person reads: a capital, then more words (`Search templates`, `Not synced yet.`). */
const WORDS = /^\p{Lu}[\p{L}'’]+( [\p{L}\p{N}'’()-]+)+[.!?…:]?$/u

/** The files the check reads: TypeScript sources of src/app and src/features, not tests. */
export function isChecked(file) {
  const path = file.split(sep).join('/')
  if (!ROOTS.some((root) => path.startsWith(`${root}/`))) return false
  if (!/\.(ts|tsx)$/.test(path) || path.endsWith('.d.ts')) return false
  return !/\.(spec|test)\.tsx?$/.test(path) && !path.includes('/__tests__/') && !path.includes('/test/')
}

/** Text a person reads: it has a letter or a key symbol, and is not a key, a path, a class list or an address. */
export function isVisibleText(raw) {
  const text = raw.replace(/\s+/g, ' ').trim()
  if (!text || PROPER_NAMES.has(text)) return false
  if (!/[\p{L}⌘⌥⇧⌃]/u.test(text)) return false
  if (/^(https?:|mailto:|data:|#|\/|\.\/)/.test(text)) return false
  // A translation key, an id or a path: words joined by `.`, `:`, `/`, `-` or `_`, no space.
  if (/^[\w@$-]+([.:/][\w@$*{}-]*)+$/.test(text)) return false
  // An identifier or a single lower-case token (`primary`, `aria-hidden`, `kit_id`).
  if (/^[a-z][\w-]*$/.test(text)) return false
  return true
}

function textOf(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return [node.text]
  if (ts.isTemplateExpression(node)) return [node.head.text, ...node.templateSpans.map((span) => span.literal.text)]
  return []
}

/** The literal text in an expression a person reads, leaving out the arguments of calls (keys). */
function visibleStrings(node, out) {
  if (!node) return out
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    out.push({ node, text: node.text })
    return out
  }
  if (ts.isTemplateExpression(node)) {
    const text = textOf(node).join(' ')
    out.push({ node, text })
    for (const span of node.templateSpans) visibleStrings(span.expression, out)
    return out
  }
  if (ts.isCallExpression(node) || ts.isNewExpression(node) || ts.isTaggedTemplateExpression(node)) return out
  if (ts.isBinaryExpression(node)) {
    // A comparison's literals are values, not text (`mode === 'edit'`).
    const comparison = [
      ts.SyntaxKind.EqualsEqualsEqualsToken,
      ts.SyntaxKind.ExclamationEqualsEqualsToken,
      ts.SyntaxKind.EqualsEqualsToken,
      ts.SyntaxKind.ExclamationEqualsToken,
    ].includes(node.operatorToken.kind)
    if (comparison) return out
    visibleStrings(node.left, out)
    visibleStrings(node.right, out)
    return out
  }
  if (ts.isConditionalExpression(node)) {
    visibleStrings(node.whenTrue, out)
    visibleStrings(node.whenFalse, out)
    return out
  }
  if (ts.isParenthesizedExpression(node) || ts.isAsExpression(node) || ts.isSatisfiesExpression?.(node)) {
    return visibleStrings(node.expression, out)
  }
  if (ts.isJsxExpression(node)) return visibleStrings(node.expression, out)
  return out
}

/** Whether `node` is an argument of a call (a key, a log line, a value), or a value compared with. */
function isValue(node) {
  for (let child = node, parent = node.parent; parent; child = parent, parent = parent.parent) {
    if ((ts.isCallExpression(parent) || ts.isNewExpression(parent)) && parent.arguments?.includes(child)) return true
    if (ts.isTaggedTemplateExpression(parent) || ts.isImportDeclaration(parent) || ts.isExportDeclaration(parent)) return true
    if (ts.isLiteralTypeNode(parent) || ts.isElementAccessExpression(parent) || ts.isCaseClause(parent)) return true
    if (ts.isPropertyAssignment(parent) && parent.name === child) return true
    if (ts.isBinaryExpression(parent) && parent.operatorToken.kind >= ts.SyntaxKind.EqualsEqualsToken && parent.operatorToken.kind <= ts.SyntaxKind.ExclamationEqualsEqualsToken) return true
    if (ts.isStatement(parent) || ts.isFunctionLike(parent) || ts.isJsxAttribute(parent)) return false
  }
  return false
}

function memberName(name) {
  if (!name) return undefined
  if (ts.isIdentifier(name) || ts.isStringLiteral(name)) return name.text
  return undefined
}

/** Calls whose first argument a person reads: a toast, or an error the workspace shows as one. */
const SHOWN_BY = new Set(['notify', 'setError', 'onError', 'setActionError'])

function showsItsArgument(node) {
  const callee = node.expression
  if (ts.isIdentifier(callee)) return SHOWN_BY.has(callee.text)
  if (!ts.isPropertyAccessExpression(callee)) return false
  if (ts.isIdentifier(callee.expression) && callee.expression.text === 'notify') return true
  return SHOWN_BY.has(callee.name.text) && callee.name.text !== 'notify'
}

/** Every hardcoded visible string of one source file, as `{ line, text }`. */
export function findRawStrings(file, source) {
  const kind = file.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS
  const sourceFile = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, kind)
  const found = []
  const component = file.endsWith('.tsx')
  const seen = new Set()
  const add = (node, raw) => {
    // A string is found once, by the first rule that finds it.
    if (!isVisibleText(raw) || seen.has(node.pos)) return
    seen.add(node.pos)
    const text = raw.replace(/\s+/g, ' ').trim()
    found.push({ line: sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile)).line + 1, text })
  }
  const visit = (node) => {
    if (ts.isJsxText(node)) {
      add(node, node.text)
    } else if (ts.isJsxAttribute(node)) {
      const name = node.name.getText(sourceFile)
      if (VISIBLE_ATTRIBUTES.has(name) && node.initializer) {
        for (const { node: at, text } of visibleStrings(node.initializer, [])) add(at, text)
      }
    } else if (ts.isPropertyAssignment(node) && VISIBLE_MEMBERS.has(memberName(node.name))) {
      for (const { node: at, text } of visibleStrings(node.initializer, [])) add(at, text)
    } else if (ts.isCallExpression(node) && showsItsArgument(node)) {
      for (const argument of node.arguments.slice(0, 1)) {
        for (const { node: at, text } of visibleStrings(argument, [])) add(at, text)
      }
    } else if (ts.isJsxExpression(node) && node.parent && (ts.isJsxElement(node.parent) || ts.isJsxFragment(node.parent))) {
      // `{busy ? 'Stop' : 'Send'}` between tags.
      for (const { node: at, text } of visibleStrings(node.expression, [])) add(at, text)
    } else if (component && (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) && WORDS.test(node.text) && !isValue(node)) {
      add(node, node.text)
    }
    ts.forEachChild(node, visit)
  }
  visit(sourceFile)
  return found
}

function sourceFiles(dir) {
  const files = []
  for (const entry of readdirSync(join(repositoryDir, dir), { withFileTypes: true })) {
    const path = `${dir}/${entry.name}`
    if (entry.isDirectory()) files.push(...sourceFiles(path))
    else if (isChecked(path)) files.push(path)
  }
  return files
}

/** `<file>: <text>` for every finding, sorted, once each. */
export function scan() {
  const keys = new Set()
  for (const root of ROOTS) {
    for (const file of sourceFiles(root)) {
      for (const { text } of findRawStrings(file, readFileSync(join(repositoryDir, file), 'utf8'))) keys.add(`${file}: ${text}`)
    }
  }
  return [...keys].sort()
}

/** Compares a scan with the baseline: what is new, and what the baseline still lists but is gone. */
export function compare(current, baseline) {
  const known = new Set(baseline)
  const now = new Set(current)
  return {
    added: current.filter((key) => !known.has(key)),
    fixed: baseline.filter((key) => !now.has(key)),
  }
}

function main() {
  const current = scan()
  const baseline = JSON.parse(readFileSync(baselinePath, 'utf8'))
  const { added, fixed } = compare(current, baseline)
  if (process.argv.includes('--shrink')) {
    const kept = baseline.filter((key) => !fixed.includes(key))
    writeFileSync(baselinePath, `${JSON.stringify(kept, null, 2)}\n`)
    console.log(`[i18n] dropped ${fixed.length} entries; the baseline lists ${kept.length}`)
  } else if (fixed.length > 0) {
    console.error(`[i18n] ${fixed.length} baseline entries are gone; run with --shrink to drop them:`)
    for (const key of fixed) console.error(`  - ${key}`)
  }
  if (added.length > 0) {
    console.error(`[i18n] ${added.length} strings are written into the interface instead of the locale files:`)
    for (const key of added) console.error(`  + ${key}`)
    console.error(`Move them to src/i18n/locales/<locale>/*.json (all ${'six'} locales) and read them with t(). Do not add them to ${relative(repositoryDir, baselinePath)}.`)
  }
  if (added.length > 0 || (fixed.length > 0 && !process.argv.includes('--shrink'))) process.exit(1)
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main()
