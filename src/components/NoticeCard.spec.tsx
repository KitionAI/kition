import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'
import { NoticeCard } from './NoticeCard'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

async function render(props: Parameters<typeof NoticeCard>[0]) {
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  await act(async () => root.render(createElement(NoticeCard, props)))
  const card = container.querySelector<HTMLElement>('[role="complementary"]')
  if (!card) throw new Error('no card')
  return {
    card,
    unmount: async () => {
      await act(async () => root.unmount())
      container.remove()
    },
  }
}

describe('NoticeCard', () => {
  it('sits 16px from the bottom-right corner by default, named by its title, and takes no focus', async () => {
    const { card, unmount } = await render({ title: 'A title', children: 'The body', testId: 'notice' })
    expect(card.dataset.placement).toBe('bottom-end')
    expect(card.style.bottom).toBe('16px')
    expect(card.style.insetInlineEnd).toBe('16px')
    expect(document.getElementById(card.getAttribute('aria-labelledby') ?? '')?.textContent).toBe('A title')
    expect(card.contains(document.activeElement)).toBe(false)
    // Without actions or onClose it has no buttons.
    expect(card.querySelectorAll('button')).toHaveLength(0)
    await unmount()
  })

  it('keeps clear of the tab strip at the top with its offset', async () => {
    const { card, unmount } = await render({ title: 'Top', placement: 'top-start', offset: { y: 48 } })
    expect(card.style.top).toBe('48px')
    expect(card.style.insetInlineStart).toBe('16px')
    await unmount()
  })

  it('runs its actions, holds a busy one, and closes on × and on an Escape nothing else took', async () => {
    const primary = vi.fn()
    const secondary = vi.fn()
    const onClose = vi.fn()
    const { card, unmount } = await render({ title: 'T', primary: { label: 'Go', onClick: primary, busy: true }, secondary: { label: 'Later', onClick: secondary }, onClose, testId: 'n' })
    const buttons = [...card.querySelectorAll<HTMLButtonElement>('button')]
    expect(buttons.map((button) => button.dataset.testid)).toEqual(['n-close', 'n-secondary', 'n-primary'])
    act(() => buttons.forEach((button) => button.click()))
    expect(primary).not.toHaveBeenCalled()
    expect(secondary).toHaveBeenCalledTimes(1)
    expect(onClose).toHaveBeenCalledTimes(1)

    const taken = (event: KeyboardEvent) => event.preventDefault()
    window.addEventListener('keydown', taken, { capture: true })
    act(() => { window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true })) })
    window.removeEventListener('keydown', taken, { capture: true })
    act(() => { window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', isComposing: true })) })
    expect(onClose).toHaveBeenCalledTimes(1)
    act(() => { window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })) })
    expect(onClose).toHaveBeenCalledTimes(2)
    await unmount()
  })
})
