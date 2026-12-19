/**
 * Turns sanitized HTML (the Markdown renderer's output, a highlighter's spans) into React elements, so a message is
 * rendered by React and nothing is injected as HTML. A caller may draw an element itself (a code block, a diagram).
 */
import { createElement, Fragment, type CSSProperties, type Key, type ReactNode } from 'react'

/** Draws `element` itself, or returns `undefined` to leave it to the default. `children` converts its children. */
export type HtmlElementOverride = (
  element: Element,
  children: () => ReactNode[],
  key: Key,
) => ReactNode | undefined

const VOID_ELEMENTS = new Set(['area', 'br', 'col', 'hr', 'img', 'input', 'source', 'track', 'wbr'])
// React refuses text between the rows and cells of a table.
const NO_TEXT_CHILDREN = new Set(['table', 'thead', 'tbody', 'tfoot', 'tr', 'colgroup'])

const ATTRIBUTE_NAMES: Record<string, string> = {
  class: 'className',
  for: 'htmlFor',
  tabindex: 'tabIndex',
  colspan: 'colSpan',
  rowspan: 'rowSpan',
  srcset: 'srcSet',
  crossorigin: 'crossOrigin',
  fetchpriority: 'fetchPriority',
  referrerpolicy: 'referrerPolicy',
  datetime: 'dateTime',
  readonly: 'readOnly',
  'xlink:href': 'xlinkHref',
  'xml:lang': 'xmlLang',
  'xml:space': 'xmlSpace',
}

const BOOLEAN_ATTRIBUTES = new Set(['disabled', 'hidden', 'open', 'readonly', 'reversed'])

function camelCase(name: string) {
  return name.replace(/[-:]([a-z])/g, (_match, letter: string) => letter.toUpperCase())
}

function styleObject(style: string): CSSProperties {
  const result: Record<string, string> = {}
  for (const declaration of style.split(';')) {
    const colon = declaration.indexOf(':')
    if (colon < 0) continue
    const property = declaration.slice(0, colon).trim()
    const value = declaration.slice(colon + 1).trim()
    if (!property || !value) continue
    result[property.startsWith('--') ? property : camelCase(property.toLowerCase())] = value
  }
  return result as CSSProperties
}

function propsOf(element: Element, key: Key) {
  const props: Record<string, unknown> = { key }
  for (const { name, value } of Array.from(element.attributes)) {
    const lower = name.toLowerCase()
    if (lower.startsWith('on')) continue
    if (lower === 'style') {
      props.style = styleObject(value)
    } else if (lower === 'checked') {
      // A task list's box shows its state; React keeps a `checked` without onChange read-only only this way.
      props.defaultChecked = true
    } else if (BOOLEAN_ATTRIBUTES.has(lower)) {
      props[ATTRIBUTE_NAMES[lower] ?? lower] = true
    } else if (lower.startsWith('data-') || lower.startsWith('aria-')) {
      props[lower] = value
    } else {
      props[ATTRIBUTE_NAMES[lower] ?? (name.includes('-') || name.includes(':') ? camelCase(name) : name)] = value
    }
  }
  return props
}

function convertChildren(parent: ParentNode, override: HtmlElementOverride | undefined): ReactNode[] {
  const nodes: ReactNode[] = []
  const skipBlankText = parent instanceof Element && NO_TEXT_CHILDREN.has(parent.localName)
  Array.from(parent.childNodes).forEach((node, index) => {
    if (node.nodeType === 3) {
      const text = node.textContent ?? ''
      if (skipBlankText && !text.trim()) return
      nodes.push(text)
    } else if (node.nodeType === 1) {
      nodes.push(convertElement(node as Element, index, override))
    }
  })
  return nodes
}

function convertElement(element: Element, key: Key, override: HtmlElementOverride | undefined): ReactNode {
  const children = () => convertChildren(element, override)
  const drawn = override?.(element, children, key)
  if (drawn !== undefined) return drawn
  const tag = element.localName
  const props = propsOf(element, key)
  if (VOID_ELEMENTS.has(tag)) return createElement(tag, props)
  return createElement(tag, props, ...children())
}

function parse(html: string): ParentNode | null {
  if (typeof DOMParser === 'undefined') return null
  return new DOMParser().parseFromString(`<!doctype html><body>${html}</body>`, 'text/html').body
}

/** The React elements of `html`; `html` must already be sanitized. */
export function htmlToReactNodes(html: string, override?: HtmlElementOverride): ReactNode {
  if (!html) return null
  const root = parse(html)
  if (!root) return html
  return createElement(Fragment, null, ...convertChildren(root, override))
}
