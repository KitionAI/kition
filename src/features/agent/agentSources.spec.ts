/**
 * The agent feature's sources stay small enough to read and take their colours from the theme's
 * tokens, so dark mode is a token swap (docs/product-ui-style.md, Dark Mode).
 */
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'

const ROOT = resolve(process.cwd(), 'src/features/agent')
const LIMIT = 800

/** The feature's own code and styles: not its specs, not the recorded turns they replay. */
function sources(directory = ROOT): string[] {
  return readdirSync(directory).flatMap((entry) => {
    const path = join(directory, entry)
    if (statSync(path).isDirectory()) return entry === '__fixtures__' ? [] : sources(path)
    return /\.(ts|tsx|css)$/.test(entry) && !/\.spec\.tsx?$/.test(entry) ? [path] : []
  })
}

/** A colour written into the code: a hex, rgb() or hsl() with numbers, or a Tailwind palette colour. */
const HARDCODED = [
  /#[0-9a-f]{3,8}\b/i,
  /\brgba?\(\s*\d/i,
  /\bhsla?\(\s*\d/i,
  /\b(?:text|bg|border|ring|fill|stroke|outline|decoration|from|via|to|shadow|accent|caret)-(?:white|black|slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)(?:-\d{2,3})?\b/,
]

/** The text a file draws with: its comments left out, which may name a colour to explain a token. */
function code(path: string) {
  return readFileSync(path, 'utf8')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
}

describe('the agent feature\'s sources', () => {
  it('has no file over 800 lines', () => {
    const files = sources()
    expect(files.length).toBeGreaterThan(50)
    const long = files
      .map((path) => ({ path: relative(process.cwd(), path), lines: readFileSync(path, 'utf8').split('\n').length }))
      .filter((file) => file.lines > LIMIT)
    expect(long).toEqual([])
  })

  it('takes every colour from a token', () => {
    const offenders = sources().flatMap((path) => code(path).split('\n')
      .filter((line) => HARDCODED.some((pattern) => pattern.test(line)))
      .map((line) => `${relative(process.cwd(), path)}: ${line.trim()}`))
    expect(offenders).toEqual([])
  })
})
