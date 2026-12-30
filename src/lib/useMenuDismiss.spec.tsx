import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useMenuDismiss } from './useMenuDismiss'

;(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let box: HTMLElement
let setOpen: (open: boolean) => void

function Menu() {
  const [open, set] = useState(false)
  setOpen = set
  useMenuDismiss(open, (target) => Boolean(target.closest('#menu')), () => set(false))
  return <>{open ? <div id="menu"><button type="button">New</button></div> : null}<iframe title="editor" /><button id="beside" type="button">Beside</button></>
}

const isOpen = () => Boolean(document.querySelector('#menu'))
const press = (key: string) => act(async () => { document.body.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key })) })

beforeEach(async () => {
  vi.spyOn(window, 'focus').mockImplementation(() => {})
  box = document.createElement('div')
  document.body.appendChild(box)
  root = createRoot(box)
  await act(async () => root.render(<Menu />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  box.remove()
  vi.restoreAllMocks()
})

it("takes the keys from the kit's editor that asked for the menu, so Escape closes it, and gives them back", async () => {
  const frame = document.querySelector('iframe')!
  frame.focus()
  expect(document.activeElement).toBe(frame)
  await act(async () => setOpen(true))
  expect(document.activeElement).not.toBe(frame)
  expect(window.focus).toHaveBeenCalledTimes(1)
  await press('ArrowDown')
  expect(isOpen()).toBe(true)
  await press('Escape')
  expect(isOpen()).toBe(false)
  expect(document.activeElement).toBe(frame)
})

it.each(['F10', 'ContextMenu'])('closes at %s pressed beside it, which opens another menu, even one kept from this window', async (key) => {
  const beside = document.querySelector<HTMLButtonElement>('#beside')!
  beside.addEventListener('keydown', (event) => event.stopPropagation())
  const pressIn = (target: Element, shiftKey = key === 'F10') =>
    act(async () => { target.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key, shiftKey })) })
  await act(async () => setOpen(true))
  await pressIn(document.querySelector('#menu button')!)
  expect(isOpen()).toBe(true)
  if (key === 'F10') {
    await pressIn(beside, false)
    expect(isOpen()).toBe(true)
  }
  await pressIn(beside)
  expect(isOpen()).toBe(false)
})

it('leaves the focus in this window where it is, and closes at a press beside the menu only', async () => {
  const beside = document.querySelector<HTMLButtonElement>('#beside')!
  beside.focus()
  await act(async () => setOpen(true))
  expect(document.activeElement).toBe(beside)
  expect(window.focus).not.toHaveBeenCalled()
  await act(async () => { document.querySelector('#menu button')!.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })) })
  expect(isOpen()).toBe(true)
  await act(async () => { beside.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })) })
  expect(isOpen()).toBe(false)
})
