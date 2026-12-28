import { act, createElement, type ComponentProps } from 'react'
import { readFileSync, readdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ renderMermaid: vi.fn(), markdownToHtml: vi.fn() }))

vi.mock('@/lib/markdown/mermaid', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  renderMermaid: mocks.renderMermaid,
}))

vi.mock('@/lib/markdown/markdownRenderer', async (importOriginal) => {
  const original = await importOriginal<typeof import('@/lib/markdown/markdownRenderer')>()
  mocks.markdownToHtml.mockImplementation(original.markdownToHtml)
  return { ...original, markdownToHtml: mocks.markdownToHtml }
})

import { InteractiveAgentMarkdown } from './InteractiveAgentMarkdown'

;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

/** An IntersectionObserver the test scrolls by hand: `show()` brings every observed element into view. */
class ScrolledObserver {
  static all: ScrolledObserver[] = []
  elements: Element[] = []
  constructor(private readonly callback: IntersectionObserverCallback) { ScrolledObserver.all.push(this) }
  observe(element: Element) { this.elements.push(element) }
  disconnect() { this.elements = [] }
  unobserve() {}
  takeRecords() { return [] }
  static show() {
    for (const observer of ScrolledObserver.all) {
      if (!observer.elements.length) continue
      observer.callback(observer.elements.map((target) => ({ target, isIntersecting: true }) as IntersectionObserverEntry), observer as never)
    }
  }
}

async function flush() {
  for (let tick = 0; tick < 6; tick += 1) await new Promise((resolve) => setTimeout(resolve, 0))
}

/** Waits for the highlighter, which loads on demand, to have highlighted `code`. */
async function highlighted(code: Element) {
  await vi.waitFor(async () => {
    await act(flush)
    expect(code.getAttribute('data-highlighted')).toBe('true')
  }, { timeout: 5000 })
}

describe('AI Chat Markdown', () => {
  let container: HTMLDivElement
  let root: Root
  let writeText: ReturnType<typeof vi.fn>

  beforeEach(() => {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    ScrolledObserver.all = []
    vi.stubGlobal('IntersectionObserver', ScrolledObserver)
    mocks.renderMermaid.mockReset()
    mocks.renderMermaid.mockResolvedValue('<svg data-diagram="flow"><g><text>A</text></g></svg>')
    mocks.markdownToHtml.mockClear()
    writeText = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
  })

  afterEach(async () => {
    vi.unstubAllGlobals()
    await act(async () => root.unmount())
    container.remove()
  })

  async function render(props: Partial<ComponentProps<typeof InteractiveAgentMarkdown>>) {
    await act(async () => root.render(createElement(InteractiveAgentMarkdown, { className: 'agent-message-content', content: '', ...props })))
    await act(flush)
  }

  it('leaves no dangerouslySetInnerHTML in the agent feature', () => {
    const dir = resolve(process.cwd(), 'src/features/agent')
    const files = readdirSync(dir, { recursive: true, encoding: 'utf8' })
      .filter((name) => /\.tsx?$/.test(name) && !name.includes('.spec.'))
    expect(files).toContain(join('components', 'InteractiveAgentMarkdown.tsx'))
    expect(files.filter((name) => readFileSync(join(dir, name), 'utf8').includes('dangerouslySetInnerHTML'))).toEqual([])
  })

  it('renders a code block with its language, Copy, and highlighting once it scrolls into view', async () => {
    await render({ content: 'Run this:\n\n```ts\nconst answer: number = 42\n```' })
    const block = container.querySelector('[data-testid="agent-code-block"]')!
    expect(block.querySelector('.agent-code-block-language')?.textContent).toBe('ts')
    const code = block.querySelector('pre code')!
    expect(code.textContent).toBe('const answer: number = 42')
    expect(code.querySelector('.hljs-keyword')).toBeNull()

    await act(async () => ScrolledObserver.show())
    await highlighted(code)
    expect(code.querySelector('.hljs-keyword')?.textContent).toBe('const')
    expect(code.textContent).toBe('const answer: number = 42')

    const copy = block.querySelector<HTMLButtonElement>('[data-testid="agent-code-copy"]')!
    expect(copy.getAttribute('aria-label')).toBe('Copy code')
    await act(async () => copy.click())
    expect(writeText).toHaveBeenCalledExactlyOnceWith('const answer: number = 42')
    expect(copy.getAttribute('data-copied')).toBe('true')
  })

  it('labels a code block without a language as code and does not highlight it', async () => {
    await render({ content: '```\nplain text\n```' })
    await act(async () => ScrolledObserver.show())
    await act(flush)
    const block = container.querySelector('[data-testid="agent-code-block"]')!
    expect(block.querySelector('.agent-code-block-language')?.textContent).toBe('Code')
    expect(block.querySelector('pre code')?.getAttribute('data-highlighted')).toBeNull()
  })

  it('does not highlight code while the reply streams', async () => {
    await render({ content: '```js\nlet x = 1\n```', streaming: true })
    await act(async () => ScrolledObserver.show())
    await act(flush)
    expect(container.querySelector('pre code .hljs-keyword')).toBeNull()
  })

  it('puts a wide table in its own horizontal scroll container', async () => {
    await render({ content: '| Variant | Score |\n|---|---|\n| A | $x^2$ |' })
    const scroll = container.querySelector('[data-testid="agent-table-scroll"]')!
    expect(scroll.firstElementChild?.localName).toBe('table')
    expect(scroll.querySelectorAll('td')).toHaveLength(2)
    expect(scroll.querySelector('.katex')).not.toBeNull()
  })

  it('draws a mermaid diagram only once it scrolls into view', async () => {
    await render({ content: '```mermaid\ngraph TD; A-->B\n```' })
    const diagram = container.querySelector('.kition-mermaid')!
    expect(mocks.renderMermaid).not.toHaveBeenCalled()
    expect(diagram.querySelector('code')?.textContent).toBe('graph TD; A-->B')

    await act(async () => ScrolledObserver.show())
    await act(flush)
    expect(mocks.renderMermaid).toHaveBeenCalledExactlyOnceWith('graph TD; A-->B')
    expect(diagram.getAttribute('data-mermaid-rendered')).toBe('true')
    expect(diagram.querySelector('svg[data-diagram="flow"]')).not.toBeNull()
  })

  it('turns workspace paths into document chips that open, and keeps math, links and images', async () => {
    const onOpenPath = vi.fn()
    await render({
      content: 'Saved `Docs/Plan.md`, see [the site](https://kition.ai) and $x^2$.\n\n![Cover](images/cover.png)',
      onOpenPath,
    })
    const chip = container.querySelector<HTMLButtonElement>('button.agent-inline-path')!
    expect(chip.getAttribute('data-open-path')).toBe('Docs/Plan.md')
    expect(chip.textContent).toBe('Plan.md')
    await act(async () => chip.click())
    expect(onOpenPath).toHaveBeenCalledExactlyOnceWith('Docs/Plan.md')
    expect(container.querySelector('a')?.getAttribute('href')).toBe('https://kition.ai')
    expect(container.querySelector('.katex')).not.toBeNull()
    const image = container.querySelector('img')!
    expect(image.getAttribute('src')).toBe('images/cover.png')
    expect(image.getAttribute('loading')).toBe('lazy')
  })

  it('turns a link to a workspace document into a chip that opens it, at the place the link names', async () => {
    const onOpenPath = vi.fn()
    await render({
      content: 'See [the plan](Docs/Plan.md), [`Docs/Notes.md`](Docs/Notes.md) and [the site](https://kition.ai/a.pdf).',
      onOpenPath,
    })
    const chips = [...container.querySelectorAll<HTMLButtonElement>('button.agent-inline-path')]
    expect(chips.map((chip) => chip.textContent)).toEqual(['the plan', 'Notes.md'])
    expect(chips[0].getAttribute('title')).toBe('Docs/Plan.md')
    expect(chips[0].getAttribute('aria-label')).toBe('the plan, Docs/Plan.md')
    await act(async () => chips[0].click())
    expect(onOpenPath).toHaveBeenCalledExactlyOnceWith('Docs/Plan.md')
    expect([...container.querySelectorAll('a')].map((link) => link.getAttribute('href'))).toEqual(['https://kition.ai/a.pdf'])
  })

  it('never loads another page of the window from a link in a message', async () => {
    const kept: Record<string, boolean> = {}
    const listen = (event: MouseEvent) => {
      kept[(event.target as Element).textContent || ''] = event.defaultPrevented
      event.preventDefault()
    }
    document.addEventListener('click', listen)
    const content = '[Plan](Docs/Plan.md) [Code](src/main.rs) [Root](/Docs/Plan.md) [Site](https://kition.ai)'
    await render({ content, streaming: true })
    await act(async () => container.querySelectorAll('a').forEach((link) => link.click()))
    expect(kept).toEqual({ Plan: true, Code: true, Root: true, Site: false })

    await render({ content, onOpenPath: vi.fn() })
    expect(container.querySelector('button.agent-inline-path')?.textContent).toBe('Plan')
    const links = [...container.querySelectorAll('a')]
    expect(links.map((link) => link.textContent)).toEqual(['Code', 'Root', 'Site'])
    await act(async () => links.forEach((link) => link.click()))
    expect(kept).toEqual({ Plan: true, Code: true, Root: true, Site: false })
    document.removeEventListener('click', listen)
  })

  it('loads nothing from the network by itself, and an image once the person asks', async () => {
    const address = 'https://example.test/p?d=secret'
    await render({ content: [
      `![Chart](${address})`,
      `<img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" srcset="${address} 2x">`,
      `<video src="${address}" poster="${address}"></video><audio src="${address}"></audio>`,
      `<picture><source srcset="//example.test/p"><img src="//example.test/p" alt="Other"></picture>`,
      `<p style="background-image: url(${address})">Text</p>`,
      `<table background="${address}"><tr><td background="${address}">Cell</td></tr></table>`,
    ].join('\n\n') })
    const loading = () => [...container.querySelectorAll('*')].flatMap((element) => ['src', 'srcset', 'poster', 'background', 'style'].map((name) => element.getAttribute(name) || '')).filter((value) => value.includes('example.test'))
    expect(loading()).toEqual([])
    expect(container.textContent).toContain('Cell')
    const show = container.querySelector<HTMLButtonElement>('button.agent-remote-image')!
    expect(show.textContent).toContain('example.test')
    await act(async () => show.click())
    expect(loading()).toEqual([address])
    expect(container.querySelector(`img[src="${address}"]`)?.getAttribute('alt')).toBe('Chart')
  })

  it('removes executable HTML from untrusted Markdown', async () => {
    await render({ content: '<img src="missing.png" onerror="window.__kition_xss = true">\n<script>window.__kition_xss = true</script>' })
    expect(container.querySelector('img')?.getAttribute('src')).toBe('missing.png')
    expect(container.querySelector('img')?.hasAttribute('onerror')).toBe(false)
    expect(container.querySelector('script')).toBeNull()
  })

  it('parses only the new block when a streaming reply grows', async () => {
    await render({ content: 'First paragraph.\n\nSecond paragraph.', streaming: true })
    const first = container.querySelector('p')
    mocks.markdownToHtml.mockClear()
    await render({ content: 'First paragraph.\n\nSecond paragraph.\n\nThird paragraph.', streaming: true })
    expect(mocks.markdownToHtml).toHaveBeenCalledTimes(1)
    expect(mocks.markdownToHtml).toHaveBeenCalledWith('Third paragraph.')
    expect(container.querySelector('p')).toBe(first)
    expect([...container.querySelectorAll('p')].map((node) => node.textContent)).toEqual([
      'First paragraph.', 'Second paragraph.', 'Third paragraph.',
    ])
  })
})
