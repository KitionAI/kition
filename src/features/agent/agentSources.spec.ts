/**
 * The agent feature's sources stay small enough to read and, with the workspace's AI Chat pane
 * (WorkspaceAgent*), take their colours from the theme's tokens, so dark mode is a token swap
 * (docs/product-ui-style.md, Dark Mode). The size limit is for source files; two specs are over it
 * (useWorkspaceAgent.spec.ts, AgentChatPanel.spec.tsx) and stay whole, since protected cases name them.
 */
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'

const ROOT = resolve(process.cwd(), 'src/features/agent')
const PANE = resolve(process.cwd(), 'src/features/workspace/components')
const LIMIT = 800

/** The feature's own code and styles: not its specs, not the recorded turns they replay. */
function sources(directory = ROOT): string[] {
  return readdirSync(directory).flatMap((entry) => {
    const path = join(directory, entry)
    if (statSync(path).isDirectory()) return entry === '__fixtures__' ? [] : sources(path)
    return /\.(ts|tsx|css)$/.test(entry) && !/\.spec\.tsx?$/.test(entry) ? [path] : []
  })
}

/** The workspace's AI Chat pane: its components and stylesheet (WorkspaceAgent*), not their specs. */
function paneSources(): string[] {
  return readdirSync(PANE)
    .filter((entry) => /^WorkspaceAgent.*\.(ts|tsx|css)$/.test(entry) && !/\.spec\.tsx?$/.test(entry))
    .map((entry) => join(PANE, entry))
}

/** CSS's named colours, but `transparent`, `currentColor` and `inherit`, which take no colour of their own. */
const NAMED = [
  'aliceblue', 'antiquewhite', 'aqua', 'aquamarine', 'azure', 'beige', 'bisque', 'black', 'blanchedalmond', 'blue',
  'blueviolet', 'brown', 'burlywood', 'cadetblue', 'chartreuse', 'chocolate', 'coral', 'cornflowerblue', 'cornsilk',
  'crimson', 'cyan', 'darkblue', 'darkcyan', 'darkgoldenrod', 'darkgray', 'darkgreen', 'darkgrey', 'darkkhaki',
  'darkmagenta', 'darkolivegreen', 'darkorange', 'darkorchid', 'darkred', 'darksalmon', 'darkseagreen', 'darkslateblue',
  'darkslategray', 'darkslategrey', 'darkturquoise', 'darkviolet', 'deeppink', 'deepskyblue', 'dimgray', 'dimgrey',
  'dodgerblue', 'firebrick', 'floralwhite', 'forestgreen', 'fuchsia', 'gainsboro', 'ghostwhite', 'gold', 'goldenrod',
  'gray', 'green', 'greenyellow', 'grey', 'honeydew', 'hotpink', 'indianred', 'indigo', 'ivory', 'khaki', 'lavender',
  'lavenderblush', 'lawngreen', 'lemonchiffon', 'lightblue', 'lightcoral', 'lightcyan', 'lightgoldenrodyellow',
  'lightgray', 'lightgreen', 'lightgrey', 'lightpink', 'lightsalmon', 'lightseagreen', 'lightskyblue', 'lightslategray',
  'lightslategrey', 'lightsteelblue', 'lightyellow', 'lime', 'limegreen', 'linen', 'magenta', 'maroon',
  'mediumaquamarine', 'mediumblue', 'mediumorchid', 'mediumpurple', 'mediumseagreen', 'mediumslateblue',
  'mediumspringgreen', 'mediumturquoise', 'mediumvioletred', 'midnightblue', 'mintcream', 'mistyrose', 'moccasin',
  'navajowhite', 'navy', 'oldlace', 'olive', 'olivedrab', 'orange', 'orangered', 'orchid', 'palegoldenrod', 'palegreen',
  'paleturquoise', 'palevioletred', 'papayawhip', 'peachpuff', 'peru', 'pink', 'plum', 'powderblue', 'purple',
  'rebeccapurple', 'red', 'rosybrown', 'royalblue', 'saddlebrown', 'salmon', 'sandybrown', 'seagreen', 'seashell',
  'sienna', 'silver', 'skyblue', 'slateblue', 'slategray', 'slategrey', 'snow', 'springgreen', 'steelblue', 'tan',
  'teal', 'thistle', 'tomato', 'turquoise', 'violet', 'wheat', 'white', 'whitesmoke', 'yellow', 'yellowgreen',
].join('|')

/** The properties that take a colour, in CSS (`border-top-color`) and in a React style object (`borderTopColor`). */
const COLOUR_PROPERTY = '(?:(?:background|border|outline|text-decoration|caret|accent|column-rule|box-shadow|text-shadow)(?:-[a-z-]+)?|color|fill|stroke|(?:background|border|outline|caret|accent)[A-Za-z]*|boxShadow|textShadow)'

/** The Tailwind utilities that take a palette colour. */
const PALETTE_UTILITY = '(?:text|bg|border(?:-[xytrblse])?|divide|placeholder|ring-offset|ring|fill|stroke|outline|decoration|from|via|to|shadow|accent|caret)'

/**
 * A colour written into the code: a hex; rgb(), hsl(), oklch() and the other colour functions with numbers; a named
 * colour given to a colour property, an SVG paint or color-mix(); or a Tailwind palette colour.
 */
const HARDCODED = [
  /#[0-9a-f]{3,8}\b/i,
  /\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(\s*[\d.]/i,
  new RegExp(`(?:^|[\\s{;,'"(])${COLOUR_PROPERTY}\\s*:\\s*[^;{}]*?(?:^|[\\s,('"])(?:${NAMED})(?=[\\s,;)'"!]|$)`, 'i'),
  new RegExp(`\\b(?:fill|stroke|color|stop-color|flood-color)=["'](?:${NAMED})["']`, 'i'),
  new RegExp(`color-mix\\([^)]*\\b(?:${NAMED})\\b`, 'i'),
  new RegExp(`\\b${PALETTE_UTILITY}-(?:white|black|slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)(?:-\\d{2,3})?(?:\\/\\d{1,3})?\\b`),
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

  it('takes every colour from a token, in the feature and in its pane', () => {
    const files = [...sources(), ...paneSources()]
    expect(paneSources().map((path) => relative(PANE, path))).toEqual(expect.arrayContaining([
      'WorkspaceAgentPane.css', 'WorkspaceAgentPane.tsx', 'WorkspaceAgentTabBar.tsx', 'WorkspaceAgentHistory.tsx',
    ]))
    const offenders = files.flatMap((path) => code(path).split('\n')
      .filter((line) => HARDCODED.some((pattern) => pattern.test(line)))
      .map((line) => `${relative(process.cwd(), path)}: ${line.trim()}`))
    expect(offenders).toEqual([])
  })

  it('catches each kind of written colour', () => {
    const caught = (line: string) => HARDCODED.some((pattern) => pattern.test(line))
    for (const line of [
      'color: #fff;', 'background: rgb(0 0 0 / 0.5);', 'border-color: hsl(210 40% 98%);', 'color: oklch(0.7 0.1 200);',
      'background: color-mix(in srgb, white 10%, transparent);', 'color: white;', 'border-top-color: crimson;',
      "style={{ backgroundColor: 'black' }}", 'fill="red"', 'className="divide-gray-200"',
      'className="placeholder-slate-400"', 'className="ring-offset-white"', 'className="border-t-red-500/50"',
      'className="text-emerald-700"',
    ]) expect(caught(line), line).toBe(true)
    for (const line of [
      'color: hsl(var(--foreground));', 'background: transparent;', 'color: currentColor;', 'border-color: inherit;',
      'background: color-mix(in srgb, hsl(var(--primary)) 10%, transparent);', 'className="text-muted-foreground"',
      'className="bg-primary/90 ring-ring ring-offset-background divide-border placeholder-muted-foreground"',
      "const label = t('agentTabs.pinChat')", 'white-space: nowrap;', '<Pin color={tone} />',
    ]) expect(caught(line), line).toBe(false)
  })
})
