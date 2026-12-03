/**
 * The difference between two texts, as the version history shows it: by line, with the unchanged lines between changes
 * collapsed to a few lines of context, and inside each changed line the words that changed.
 *
 * Both diffs are Myers' O(ND) shortest edit script over tokens (lines, or words), after the common head and tail are
 * set aside. A difference too large to search (`MAX_EDITS`) is told as everything removed then everything added.
 */

export type DiffKind = 'same' | 'added' | 'removed'
export type DiffOp = { kind: DiffKind; text: string }

/** A run of a changed line's text: `changed` when this side alone has it. */
export type WordPart = { text: string; changed: boolean }

/** A line of a diff: its kind, its number before and after (where it has one), and its word parts when paired. */
export type DiffLine = { kind: DiffKind; text: string; before?: number; after?: number; parts?: WordPart[] }
/** A diff's rows: lines, and runs of unchanged lines left out. */
export type DiffRow = DiffLine | { kind: 'skipped'; count: number }

/** The most edits the search looks for before it gives up and tells the middle whole. */
const MAX_EDITS = 2000
/** How many unchanged lines a diff shows around each change, by default. */
export const CONTEXT_LINES = 3

/** The shortest edit script from `a` to `b` (no common head or tail), as ops. */
function shortestEdit(a: readonly string[], b: readonly string[]): DiffOp[] | null {
  const n = a.length
  const m = b.length
  if (!n) return b.map((text) => ({ kind: 'added', text }))
  if (!m) return a.map((text) => ({ kind: 'removed', text }))
  const max = Math.min(n + m, MAX_EDITS)
  // `trace[d]` holds the furthest x of each diagonal k in [-d-1, d+1] before step d, at index k + d + 1.
  const trace: Int32Array[] = []
  let v = new Int32Array(3)
  for (let d = 0; d <= max; d += 1) {
    const before = v
    trace.push(before)
    v = new Int32Array(2 * d + 5)
    const at = (array: Int32Array, width: number, k: number) => array[k + width + 1] ?? 0
    for (let k = -d; k <= d; k += 2) {
      const down = k === -d || (k !== d && at(before, d, k - 1) < at(before, d, k + 1))
      let x = down ? at(before, d, k + 1) : at(before, d, k - 1) + 1
      let y = x - k
      while (x < n && y < m && a[x] === b[y]) {
        x += 1
        y += 1
      }
      v[k + d + 2] = x
      if (x >= n && y >= m) return backtrack(trace, a, b)
    }
  }
  return null
}

function backtrack(trace: Int32Array[], a: readonly string[], b: readonly string[]): DiffOp[] {
  const ops: DiffOp[] = []
  let x = a.length
  let y = b.length
  for (let d = trace.length - 1; d >= 0; d -= 1) {
    const v = trace[d]
    const at = (k: number) => v[k + d + 1] ?? 0
    const k = x - y
    const down = k === -d || (k !== d && at(k - 1) < at(k + 1))
    const previousK = down ? k + 1 : k - 1
    const previousX = at(previousK)
    const previousY = previousX - previousK
    while (x > previousX && y > previousY) {
      ops.push({ kind: 'same', text: a[x - 1] })
      x -= 1
      y -= 1
    }
    if (d > 0) {
      if (down) ops.push({ kind: 'added', text: b[y - 1] })
      else ops.push({ kind: 'removed', text: a[x - 1] })
    }
    x = previousX
    y = previousY
  }
  return ops.reverse()
}

/** The edit script from `a` to `b`, token by token. */
export function diffTokens(a: readonly string[], b: readonly string[]): DiffOp[] {
  let head = 0
  while (head < a.length && head < b.length && a[head] === b[head]) head += 1
  let endA = a.length
  let endB = b.length
  while (endA > head && endB > head && a[endA - 1] === b[endB - 1]) {
    endA -= 1
    endB -= 1
  }
  const middleA = a.slice(head, endA)
  const middleB = b.slice(head, endB)
  const middle = shortestEdit(middleA, middleB) ?? [
    ...middleA.map((text): DiffOp => ({ kind: 'removed', text })),
    ...middleB.map((text): DiffOp => ({ kind: 'added', text })),
  ]
  const same = (text: string): DiffOp => ({ kind: 'same', text })
  return [...a.slice(0, head).map(same), ...middle, ...a.slice(endA).map(same)]
}

const LINE_BREAK = /\r\n|\r|\n/

/** The lines of `text`; an empty text has none. */
export function splitLines(text: string): string[] {
  return text ? text.split(LINE_BREAK) : []
}

/**
 * The words of a line: runs of letters and digits of one word, runs of white space, and each other character alone
 * (punctuation, and the characters of scripts written without spaces, such as Chinese and Japanese).
 */
const WORD = /\s+|(?:(?![\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}])[\p{L}\p{N}\p{M}_])+|[\s\S]/gu

export function splitWords(line: string): string[] {
  return line.match(WORD) ?? []
}

/** Joins neighbouring parts of one kind. */
function joined(parts: WordPart[]): WordPart[] {
  const out: WordPart[] = []
  for (const part of parts) {
    const last = out[out.length - 1]
    if (last && last.changed === part.changed) last.text += part.text
    else out.push({ ...part })
  }
  return out
}

/** The parts of a changed line, each side's: what both have, and what only that side has. */
export function diffWords(before: string, after: string): { before: WordPart[]; after: WordPart[] } {
  const ops = diffTokens(splitWords(before), splitWords(after))
  return {
    before: joined(ops.filter((op) => op.kind !== 'added').map((op) => ({ text: op.text, changed: op.kind === 'removed' }))),
    after: joined(ops.filter((op) => op.kind !== 'removed').map((op) => ({ text: op.text, changed: op.kind === 'added' }))),
  }
}

/** How much of two lines is the same, 0 to 1, by the characters of the words they share. */
function likeness(parts: { before: WordPart[]; after: WordPart[] }): number {
  const kept = parts.after.filter((part) => !part.changed && part.text.trim()).reduce((sum, part) => sum + part.text.length, 0)
  const total = Math.max(
    parts.before.reduce((sum, part) => sum + part.text.trim().length, 0),
    parts.after.reduce((sum, part) => sum + part.text.trim().length, 0),
  )
  return total ? kept / total : 0
}

/** Below this likeness two lines are told as one removed and one added, without word highlights. */
const MIN_LIKENESS = 0.3

/**
 * The lines from `before` to `after`, numbered: in each run of changes the removed lines come first, then the added
 * ones, and the n-th removed line is paired with the n-th added one for its word parts when the two are alike.
 */
export function diffLines(before: string, after: string): DiffLine[] {
  const ops = diffTokens(splitLines(before), splitLines(after))
  const lines: DiffLine[] = []
  let beforeLine = 0
  let afterLine = 0
  let index = 0
  while (index < ops.length) {
    const op = ops[index]
    if (op.kind === 'same') {
      beforeLine += 1
      afterLine += 1
      lines.push({ kind: 'same', text: op.text, before: beforeLine, after: afterLine })
      index += 1
      continue
    }
    const removed: DiffLine[] = []
    const added: DiffLine[] = []
    while (index < ops.length && ops[index].kind !== 'same') {
      const change = ops[index]
      if (change.kind === 'removed') {
        beforeLine += 1
        removed.push({ kind: 'removed', text: change.text, before: beforeLine })
      } else {
        afterLine += 1
        added.push({ kind: 'added', text: change.text, after: afterLine })
      }
      index += 1
    }
    for (let pair = 0; pair < Math.min(removed.length, added.length); pair += 1) {
      const parts = diffWords(removed[pair].text, added[pair].text)
      if (likeness(parts) < MIN_LIKENESS) continue
      removed[pair].parts = parts.before
      added[pair].parts = parts.after
    }
    lines.push(...removed, ...added)
  }
  return lines
}

/** `lines` with each run of unchanged lines farther than `context` from a change left out (a `skipped` row). */
export function collapseUnchanged(lines: readonly DiffLine[], context = CONTEXT_LINES): DiffRow[] {
  const near = new Array<boolean>(lines.length).fill(false)
  lines.forEach((line, index) => {
    if (line.kind === 'same') return
    for (let at = Math.max(0, index - context); at <= Math.min(lines.length - 1, index + context); at += 1) near[at] = true
  })
  const rows: DiffRow[] = []
  let skipped = 0
  lines.forEach((line, index) => {
    if (near[index]) {
      if (skipped) rows.push({ kind: 'skipped', count: skipped })
      skipped = 0
      rows.push(line)
    } else {
      skipped += 1
    }
  })
  if (skipped) rows.push({ kind: 'skipped', count: skipped })
  return rows
}

/** The rows a text change shows: its lines with the unchanged ones collapsed to `context` lines around each change. */
export function textDiffRows(before: string, after: string, context = CONTEXT_LINES): DiffRow[] {
  return collapseUnchanged(diffLines(before, after), context)
}
