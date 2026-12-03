import { describe, expect, it } from 'vitest'

import { collapseUnchanged, diffLines, diffTokens, diffWords, splitWords, textDiffRows, type DiffLine } from './textDiff'

const kinds = (lines: readonly { kind: string }[]) => lines.map((line) => line.kind)

/** Applies an edit script to its `before` side and answers the `after` side, to check the script is whole. */
function replay(ops: ReturnType<typeof diffTokens>) {
  return {
    before: ops.filter((op) => op.kind !== 'added').map((op) => op.text),
    after: ops.filter((op) => op.kind !== 'removed').map((op) => op.text),
  }
}

describe('diffTokens', () => {
  it('finds the shortest edit script', () => {
    const a = ['a', 'b', 'c', 'a', 'b', 'b', 'a']
    const b = ['c', 'b', 'a', 'b', 'a', 'c']
    const ops = diffTokens(a, b)
    expect(replay(ops)).toEqual({ before: a, after: b })
    // Myers' example: five edits.
    expect(ops.filter((op) => op.kind !== 'same')).toHaveLength(5)
  })

  it('handles empty sides and equal sides', () => {
    expect(diffTokens([], ['x'])).toEqual([{ kind: 'added', text: 'x' }])
    expect(diffTokens(['x'], [])).toEqual([{ kind: 'removed', text: 'x' }])
    expect(diffTokens(['x', 'y'], ['x', 'y'])).toEqual([{ kind: 'same', text: 'x' }, { kind: 'same', text: 'y' }])
  })

  it('keeps every token of large random sequences', () => {
    let seed = 7
    const random = () => {
      seed = (seed * 1103515245 + 12345) % 2147483648
      return seed / 2147483648
    }
    const a = Array.from({ length: 300 }, () => String(Math.floor(random() * 6)))
    const b = Array.from({ length: 280 }, () => String(Math.floor(random() * 6)))
    expect(replay(diffTokens(a, b))).toEqual({ before: a, after: b })
  })
})

describe('diffLines', () => {
  it('numbers lines and puts the removed lines of a change before the added ones', () => {
    const lines = diffLines('one\ntwo\nthree', 'one\nTWO\nthree\nfour')
    expect(lines.map(({ kind, text, before, after }) => ({ kind, text, before, after }))).toEqual([
      { kind: 'same', text: 'one', before: 1, after: 1 },
      { kind: 'removed', text: 'two', before: 2, after: undefined },
      { kind: 'added', text: 'TWO', before: undefined, after: 2 },
      { kind: 'same', text: 'three', before: 3, after: 3 },
      { kind: 'added', text: 'four', before: undefined, after: 4 },
    ])
  })

  it('highlights the changed words of a changed line', () => {
    const [, removed, added] = diffLines('# Plan\nShip the beta on Monday', '# Plan\nShip the release on Friday')
    expect(removed.parts).toEqual([
      { text: 'Ship the ', changed: false },
      { text: 'beta', changed: true },
      { text: ' on ', changed: false },
      { text: 'Monday', changed: true },
    ])
    expect(added.parts).toEqual([
      { text: 'Ship the ', changed: false },
      { text: 'release', changed: true },
      { text: ' on ', changed: false },
      { text: 'Friday', changed: true },
    ])
  })

  it('does not pair lines that have little in common', () => {
    const lines = diffLines('alpha beta gamma', 'completely different words')
    expect(kinds(lines)).toEqual(['removed', 'added'])
    expect(lines.every((line) => !line.parts)).toBe(true)
  })

  it('reads an empty side as no lines', () => {
    expect(kinds(diffLines('', 'a\nb'))).toEqual(['added', 'added'])
    expect(kinds(diffLines('a', ''))).toEqual(['removed'])
    expect(diffLines('', '')).toEqual([])
  })
})

describe('diffWords', () => {
  it('splits words, spaces and punctuation, and each character of scripts without spaces', () => {
    expect(splitWords('Hello, world!')).toEqual(['Hello', ',', ' ', 'world', '!'])
    expect(splitWords('版本历史')).toEqual(['版', '本', '历', '史'])
    expect(splitWords('Привет мир')).toEqual(['Привет', ' ', 'мир'])
  })

  it('marks only the characters that changed in Chinese text', () => {
    const { before, after } = diffWords('今天发布测试版', '今天发布正式版')
    expect(before).toEqual([{ text: '今天发布', changed: false }, { text: '测试', changed: true }, { text: '版', changed: false }])
    expect(after).toEqual([{ text: '今天发布', changed: false }, { text: '正式', changed: true }, { text: '版', changed: false }])
  })
})

describe('collapseUnchanged', () => {
  it('keeps a few lines of context around each change and counts the lines left out', () => {
    const before = Array.from({ length: 20 }, (_, index) => `line ${index + 1}`).join('\n')
    const after = before.replace('line 10', 'line ten')
    const rows = textDiffRows(before, after, 2)
    expect(rows.map((row) => (row.kind === 'skipped' ? `…${row.count}` : `${row.kind}:${row.text}`))).toEqual([
      '…7',
      'same:line 8',
      'same:line 9',
      'removed:line 10',
      'added:line ten',
      'same:line 11',
      'same:line 12',
      '…8',
    ])
  })

  it('joins the context of changes close together', () => {
    const lines: DiffLine[] = [
      { kind: 'removed', text: 'a' },
      { kind: 'same', text: 'b' },
      { kind: 'same', text: 'c' },
      { kind: 'added', text: 'd' },
    ]
    expect(kinds(collapseUnchanged(lines, 1))).toEqual(['removed', 'same', 'same', 'added'])
  })
})
