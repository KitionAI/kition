import { afterEach, describe, expect, it, vi } from 'vitest'

import { COMPOSER_FOCUS_EVENT, focusAgentComposer, takeComposerFocusRequest } from './composerFocus'

describe('the focus of the message box', () => {
  afterEach(() => vi.useRealTimers())

  it('is asked for at once, and waits for a box that is not shown yet', () => {
    const shown = vi.fn()
    window.addEventListener(COMPOSER_FOCUS_EVENT, shown)
    focusAgentComposer()
    window.removeEventListener(COMPOSER_FOCUS_EVENT, shown)
    expect(shown).toHaveBeenCalledOnce()
    expect(takeComposerFocusRequest()).toBe(true)
    // One request, one box.
    expect(takeComposerFocusRequest()).toBe(false)
  })

  it('is not taken from the person by a box shown much later', () => {
    vi.useFakeTimers()
    focusAgentComposer()
    vi.advanceTimersByTime(10_000)
    expect(takeComposerFocusRequest()).toBe(false)
  })
})
