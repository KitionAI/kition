#!/usr/bin/env node
/**
 * Fails on English text written straight into the interface instead of the locale files
 * (src/i18n/locales/<locale>/*.json, read through `t`).
 *
 * It reads every source file of src/app and src/features (not tests) and finds:
 * - text between JSX tags (`<span>Close</span>`, `<p>Saved.</p>`, `<button>cancel</button>`);
 * - a string in a visible JSX attribute (`aria-label`, `title`, `placeholder`, `alt`, `label`,
 *   `message`, `description`, any `*Label`, `*Title`, `*Text`, ...), also inside its expression
 *   (`aria-label={open ? 'Close' : 'Open'}`);
 * - a string in a visible object member (`label: 'Close'`, `shortcut: '⌘W'`, `purpose: 'Save As'`);
 * - a string passed to `notify` / `notify.*` / `toast*` (the toasts), `confirm` / `alert`
 *   (`window.confirm` too), or an error's setter or handler (`setError`, `setAgentError`,
 *   `onError`), and the visible members and states of their options
 *   (`confirm({ message: 'delete', confirmLabel: 'cancel' })`,
 *   `notify.promise(p, { loading: 'Loading...', success: 'Saved.' })`);
 * - an amount with a unit (`'0 KB'`, `` `${size} MB` ``) outside calls and comparisons;
 * - in a component file (`.tsx`), any other string that reads as words, one capitalized word too
 *   (`return 'Not synced yet'`, `busy ? 'Stop' : 'Send'`), also a template with values
 *   (`` session.title || `Chat #${session.id}` ``), outside calls and comparisons.
 * Text between tags, in a visible attribute or passed to a toast or a confirmation counts even when
 * it looks like an identifier or a key (`Loading...`, `cancel`): a person reads it as it is. Elsewhere a
 * string passed to a call (a translation key such as `t('composer.send')`) is not text.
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
  'hint',
  'label',
  'message',
  'placeholder',
  'title',
  'tooltip',
])

/** Object members a person reads: a menu row's label, a command's title, a shortcut's keys, a dialog's title. */
const VISIBLE_MEMBERS = new Set(['ariaLabel', 'description', 'hint', 'label', 'message', 'placeholder', 'purpose', 'shortcut', 'title', 'tooltip'])

/** Attribute and member names that end in a visible part: `confirmLabel`, `emptyText`, `dialogTitle`. */
const VISIBLE_SUFFIX = /.(Label|Title|Text|Placeholder|Description|Message|Tooltip|Hint)$/

const isVisibleAttribute = (name) => VISIBLE_ATTRIBUTES.has(name) || VISIBLE_SUFFIX.test(name)
const isVisibleMember = (name) => Boolean(name) && (VISIBLE_MEMBERS.has(name) || VISIBLE_SUFFIX.test(name))

/** Names a person reads as they are in every language. */
const PROPER_NAMES = new Set([
  'Kition', 'Kition Account', 'Kition Agent', 'Kition Desktop', 'Kition SDK', 'GitHub', 'Discord', 'Reddit',
  'Consolas', 'Fira Code', 'JetBrains Mono', 'Menlo',
])

/**
 * Words a person reads: a capital, then more words (`Search templates`, `Not synced yet.`), or one
 * capitalized word of three letters or more (`Send`; not a monogram such as `Cx`).
 */
const WORDS = /^(\p{Lu}[\p{L}'’]+( [\p{L}\p{N}'’()-]+)+|\p{Lu}\p{Ll}[\p{L}'’]+)[.!?…:]?$/u

/** One word that is a name in code, not text: a key's name, a type, an HTTP method. */
const CODE_WORDS = new Set([
  'ArrowDown', 'ArrowLeft', 'ArrowRight', 'ArrowUp', 'Backspace', 'Delete', 'End', 'Enter', 'Escape', 'Home',
  'PageDown', 'PageUp', 'Space', 'Tab', 'Alt', 'Control', 'Meta', 'Shift',
  'Error', 'Infinity', 'NaN',
])

/** A template's words: a capitalized word of three letters or more, or two words (`Chat #`, `of ${total} rows`). */
const TEMPLATE_WORDS = /(^|[^\p{L}\p{N}_$.-])(\p{Lu}\p{Ll}{2,}|\p{L}{2,} \p{L}{2,})/u

/** An amount and its unit (`0 KB`, `12 MB/s`, `3 ms`): the unit's name is text in each language. */
const AMOUNT = /^[-+]?[\d.,]+ ?(B|KB|kB|MB|GB|TB|bytes?|ms|sec|secs|min|mins|hr|hrs)(\/s)?$/

/** The files the check reads: TypeScript sources of src/app and src/features, not tests. */
export function isChecked(file) {
  const path = file.split(sep).join('/')
  if (!ROOTS.some((root) => path.startsWith(`${root}/`))) return false
  if (!/\.(ts|tsx)$/.test(path) || path.endsWith('.d.ts')) return false
  return !/\.(spec|test)\.tsx?$/.test(path) && !path.includes('/__tests__/') && !path.includes('/test/')
}

/** Text that is shown as it is: it has a letter or a key symbol, and is not a name or an address. */
export function isShownText(raw) {
  const text = raw.replace(/\s+/g, ' ').trim()
  if (!text || PROPER_NAMES.has(text)) return false
  if (!/[\p{L}⌘⌥⇧⌃]/u.test(text)) return false
  return !/^(https?:|mailto:|data:)/.test(text)
}

/** Text a person reads: shown text that is not a key, a path, a class list or an identifier either. */
export function isVisibleText(raw) {
  const text = raw.replace(/\s+/g, ' ').trim()
  if (!isShownText(text)) return false
  if (/^(#|\/|\.\/)/.test(text)) return false
  // A translation key, an id or a path: words joined by `.`, `:`, `/`, `-` or `_`, no space, no
  // empty part (`Saved.` and `Loading...` are text).
  if (/^[\w@$-]+([.:/][\w@$*{}-]+)+$/.test(text)) return false
  // An identifier or a single lower-case token (`primary`, `aria-hidden`, `kit_id`).
  if (/^[a-z][\w-]*$/.test(text)) return false
  return true
}

function textOf(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return [node.text]
  if (ts.isTemplateExpression(node)) return [node.head.text, ...node.templateSpans.map((span) => span.literal.text)]
  return []
}

/** A template's text with `0` for each value (`${size} KB` reads `0 KB`). */
function templateShape(node) {
  return textOf(node).join('0')
}

/** Whether a string or template outside JSX is an amount with a unit. */
function isAmount(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return AMOUNT.test(node.text.trim())
  if (ts.isTemplateExpression(node)) return AMOUNT.test(templateShape(node).trim())
  return false
}

/** The literal text in an expression a person reads, leaving out the arguments of calls (keys). */
function visibleStrings(node, out) {
  if (!node) return out
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    out.push({ node, text: node.text })
    return out
  }
  if (ts.isTemplateExpression(node)) {
    // `shape` keeps the template's form for telling a key (`createMenu.format.${id}`) from text.
    out.push({ node, text: textOf(node).join(' '), shape: textOf(node).join('{}') })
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

/** Whether a template with values reads as words (`Chat #${id}`), not a key, a path or a class list. */
function isTemplateText(node) {
  const literal = textOf(node).join('')
  // A part of an address (`${url}?subject=Kition%20Support`): no space, and a character of a URL.
  if (!/\s/.test(literal) && /[?=&%/]/.test(literal)) return false
  const text = textOf(node).join(' ').replace(/\s+/g, ' ').trim()
  return TEMPLATE_WORDS.test(text) && isVisibleText(text) && isVisibleText(textOf(node).join('{}'))
}

/** The states of a toast's options a person reads (`notify.promise(p, { loading, success, error })`). */
const TOAST_STATES = new Set(['loading', 'success', 'error', 'info', 'warning'])

/** The strings of a toast option's value, also those a function returns (`success: (n) => `Saved ${n}``). */
function stateStrings(node, out) {
  if (node && (ts.isArrowFunction(node) || ts.isFunctionExpression(node))) {
    if (!ts.isBlock(node.body)) return visibleStrings(node.body, out)
    const visitReturns = (child) => {
      if (ts.isReturnStatement(child)) visibleStrings(child.expression, out)
      else if (!ts.isFunctionLike(child)) ts.forEachChild(child, visitReturns)
    }
    ts.forEachChild(node.body, visitReturns)
    return out
  }
  return visibleStrings(node, out)
}

/** Calls whose first argument a person reads: a toast, a confirmation, or an error the window shows. */
const SHOWN_BY = new Set(['notify', 'alert', 'confirm'])
const isToast = (name) => /^toast($|[A-Z])/.test(name)
/** An error's setter or handler, whose error is shown: `setError`, `setAgentError`, `onError`, `onSaveError`. */
const isErrorSetter = (name) => /^(set|on)([A-Z]\w*)?Error$/.test(name)
const showsArgument = (name) => SHOWN_BY.has(name) || isToast(name) || isErrorSetter(name)

function showsItsArgument(node) {
  const callee = node.expression
  if (ts.isIdentifier(callee)) return showsArgument(callee.text)
  if (!ts.isPropertyAccessExpression(callee)) return false
  // `notify.error(...)`, `toast.success(...)`
  if (ts.isIdentifier(callee.expression) && (callee.expression.text === 'notify' || isToast(callee.expression.text))) return true
  // `window.confirm(...)`, `props.setError(...)`
  return showsArgument(callee.name.text) && callee.name.text !== 'notify'
}

/** Every hardcoded visible string of one source file, as `{ line, text }`. */
export function findRawStrings(file, source) {
  const kind = file.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS
  const sourceFile = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, kind)
  const found = []
  const component = file.endsWith('.tsx')
  const seen = new Set()
  // `shown`: the text is shown as it is (between tags, in a visible attribute, in a toast), so a
  // word that looks like a key or an identifier counts too.
  const add = (node, raw, shown = false, shape = raw) => {
    // A string is found once, by the first rule that finds it.
    if (!(shown ? isShownText(raw) : isVisibleText(raw) && isVisibleText(shape)) || seen.has(node.pos)) return
    seen.add(node.pos)
    const text = raw.replace(/\s+/g, ' ').trim()
    found.push({ line: sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile)).line + 1, text })
  }
  const visit = (node) => {
    if (ts.isJsxText(node)) {
      add(node, node.text, true)
    } else if (ts.isJsxAttribute(node)) {
      const name = node.name.getText(sourceFile)
      if (isVisibleAttribute(name) && node.initializer) {
        for (const { node: at, text } of visibleStrings(node.initializer, [])) add(at, text, true)
      }
    } else if (ts.isPropertyAssignment(node) && isVisibleMember(memberName(node.name))) {
      for (const { node: at, text, shape } of visibleStrings(node.initializer, [])) add(at, text, false, shape)
    } else if (ts.isCallExpression(node) && showsItsArgument(node)) {
      for (const argument of node.arguments.slice(0, 1)) {
        for (const { node: at, text } of visibleStrings(argument, [])) add(at, text, true)
      }
      // The options a person reads, shown as they are, also a word that looks like a key:
      // `confirm({ message: 'delete', confirmLabel: 'cancel' })`, `notify.error(e, { description: 'retry' })`,
      // and a toast promise's states (`notify.promise(p, { loading: 'Loading...', success: 'Saved.' })`).
      for (const argument of node.arguments) {
        if (!ts.isObjectLiteralExpression(argument)) continue
        for (const member of argument.properties) {
          if (!ts.isPropertyAssignment(member)) continue
          const name = memberName(member.name)
          if (isVisibleMember(name)) {
            for (const { node: at, text } of visibleStrings(member.initializer, [])) add(at, text, true)
          } else if (TOAST_STATES.has(name)) {
            for (const { node: at, text } of stateStrings(member.initializer, [])) add(at, text, true)
          }
        }
      }
    } else if (ts.isJsxExpression(node) && node.parent && (ts.isJsxElement(node.parent) || ts.isJsxFragment(node.parent))) {
      // `{busy ? 'Stop' : 'Send'}` between tags.
      for (const { node: at, text } of visibleStrings(node.expression, [])) add(at, text, true)
    } else if ((ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node) || ts.isTemplateExpression(node)) && isAmount(node) && !isValue(node)) {
      add(node, ts.isTemplateExpression(node) ? templateShape(node) : node.text, true)
    } else if (component && (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) && WORDS.test(node.text) && !CODE_WORDS.has(node.text) && !isValue(node)) {
      add(node, node.text)
    } else if (component && ts.isTemplateExpression(node) && isTemplateText(node) && !isValue(node)) {
      add(node, textOf(node).join(' '))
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
