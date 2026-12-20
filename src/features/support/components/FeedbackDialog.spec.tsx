import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const submitFeedbackReport = vi.hoisted(() => vi.fn())
const notify = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }))
const account = vi.hoisted(() => ({ current: { state: { status: 'connected', session: { access_token: 'token-1', user_email: 'ada@example.com' } } } }))

vi.mock('@/services/desktop', () => ({ submitFeedbackReport }))
vi.mock('@/lib/notify', () => ({ notify }))
vi.mock('@/features/account/hooks/useKitionAccount', () => ({ useKitionAccount: () => account.current }))

import { closeFeedbackDialog, openFeedbackDialog } from '../feedbackDialog'
import { clearFeedbackDraft } from '../lib/feedbackDraft'
import { FeedbackDialogHost } from './FeedbackDialog'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const MESSAGE = 'The export button does nothing on a large sheet.'
let container: HTMLDivElement
let root: Root | null = null

const dialog = () => document.querySelector<HTMLElement>('[data-testid="feedback-dialog"]')
const byTestId = <T extends HTMLElement>(id: string) => document.querySelector<T>(`[data-testid="${id}"]`)
const buttonNamed = (label: string) =>
  Array.from(document.querySelectorAll<HTMLButtonElement>('button')).find((button) => button.textContent?.trim() === label || button.getAttribute('aria-label') === label)

function image(name: string, size = 1024, type = 'image/png') {
  const file = new File(['png'], name, { type })
  Object.defineProperty(file, 'size', { value: size })
  return file
}

async function type(value: string) {
  const textarea = byTestId<HTMLTextAreaElement>('feedback-message')!
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(textarea, value)
    textarea.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

async function paste(files: File[]) {
  const event = new Event('paste', { bubbles: true, cancelable: true })
  Object.defineProperty(event, 'clipboardData', { value: { files, items: [], types: ['Files'] } })
  await act(async () => byTestId('feedback-message')!.dispatchEvent(event))
}

async function drop(files: File[]) {
  const target = byTestId('feedback-screenshots')!
  for (const name of ['dragover', 'drop']) {
    const event = new Event(name, { bubbles: true, cancelable: true })
    Object.defineProperty(event, 'dataTransfer', { value: { files, items: [], types: ['Files'] } })
    await act(async () => target.dispatchEvent(event))
  }
}

async function show() {
  await act(async () => openFeedbackDialog())
}

async function submit() {
  await act(async () => {
    byTestId<HTMLButtonElement>('feedback-submit')!.click()
    await Promise.resolve()
  })
}

beforeEach(async () => {
  submitFeedbackReport.mockReset().mockResolvedValue({ ticket_id: 'ticket-7', accepted_at: '2026-12-20T10:00:00Z' })
  notify.success.mockReset()
  notify.error.mockReset()
  container = document.createElement('div')
  document.body.appendChild(container)
  await act(async () => {
    root = createRoot(container)
    root.render(createElement(FeedbackDialogHost))
  })
})

afterEach(async () => {
  await act(async () => closeFeedbackDialog())
  clearFeedbackDraft()
  await act(async () => root?.unmount())
  root = null
  container.remove()
  window.localStorage.clear()
})

describe('the feedback dialog', () => {
  it('opens on request, with the account email filled in, and closes with Cancel', async () => {
    expect(dialog()).toBeNull()
    await show()
    expect(dialog()).not.toBeNull()
    expect(byTestId<HTMLInputElement>('feedback-email')?.value).toBe('ada@example.com')
    await act(async () => buttonNamed('Cancel')?.click())
    expect(dialog()).toBeNull()
  })

  it('closes with Esc as one layer: the page under it (Settings) sees the key as handled', async () => {
    await show()
    await type(MESSAGE)
    const escape = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
    await act(async () => byTestId('feedback-message')!.dispatchEvent(escape))
    expect(escape.defaultPrevented).toBe(true)
    expect(dialog()).toBeNull()
    expect(JSON.parse(window.localStorage.getItem('kition:feedback:draft')!).message).toBe(MESSAGE)
  })

  it('keeps the draft on this computer when it is closed, and after a reload of the window', async () => {
    await show()
    await type(MESSAGE)
    await act(async () => closeFeedbackDialog())
    expect(JSON.parse(window.localStorage.getItem('kition:feedback:draft')!)).toEqual({ message: MESSAGE, email: 'ada@example.com' })
    await show()
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe(MESSAGE)
  })

  it('takes pasted and dropped screenshots, refuses what is not an image or too large, and holds three at most', async () => {
    await show()
    await paste([image('one.png')])
    await vi.waitFor(() => expect(document.querySelectorAll('[data-testid="feedback-screenshot"]')).toHaveLength(1))
    expect(byTestId('feedback-screenshots-text-only')?.textContent).toContain('screenshots are not sent')
    await drop([image('notes.txt', 10, 'text/plain'), image('huge.png', 6 * 1024 * 1024), image('two.png'), image('three.png'), image('four.png')])
    await vi.waitFor(() => expect(document.querySelectorAll('[data-testid="feedback-screenshot"]')).toHaveLength(3))
    const refused = byTestId('feedback-screenshots-refused')?.textContent ?? ''
    expect(refused).toContain('notes.txt is not an image')
    expect(refused).toContain('huge.png is larger than 5 MB')
    expect(refused).toContain('four.png was not added')
    await act(async () => buttonNamed('Remove one.png')?.click())
    expect(document.querySelectorAll('[data-testid="feedback-screenshot"]')).toHaveLength(2)
  })

  it('sends the text and the email only, then closes, forgets the draft and says what happened in a toast', async () => {
    await show()
    await type(MESSAGE)
    await paste([image('shot.png')])
    await vi.waitFor(() => expect(document.querySelectorAll('[data-testid="feedback-screenshot"]')).toHaveLength(1))
    await submit()
    expect(submitFeedbackReport).toHaveBeenCalledWith({ description: MESSAGE, contact_email: 'ada@example.com', access_token: 'token-1' })
    expect(notify.success).toHaveBeenCalledWith('Feedback sent', {
      description: 'The screenshot was not attached: the feedback service takes text only. Ticket ID: ticket-7',
    })
    expect(dialog()).toBeNull()
    expect(window.localStorage.getItem('kition:feedback:draft')).toBeNull()
    await show()
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe('')
    expect(document.querySelectorAll('[data-testid="feedback-screenshot"]')).toHaveLength(0)
  })

  it('names the ticket alone when no screenshot was left out', async () => {
    await show()
    await type(MESSAGE)
    await submit()
    expect(notify.success).toHaveBeenCalledWith('Feedback sent', { description: 'Ticket ID: ticket-7' })
  })

  it('keeps the dialog and the draft when sending fails, and says why on the dialog', async () => {
    submitFeedbackReport.mockRejectedValueOnce(new Error('offline'))
    await show()
    await type(MESSAGE)
    await submit()
    expect(dialog()).not.toBeNull()
    expect(document.querySelector('[role="alert"]')?.textContent).toContain('Could not send feedback')
    expect(notify.success).not.toHaveBeenCalled()
    expect(JSON.parse(window.localStorage.getItem('kition:feedback:draft')!).message).toBe(MESSAGE)
  })

  it('disables Submit at once while sending and shows its spinner only after 200 ms', async () => {
    let finish: (value: unknown) => void = () => undefined
    submitFeedbackReport.mockReturnValueOnce(new Promise((resolve) => { finish = resolve }))
    await show()
    await type(MESSAGE)
    await submit()
    const send = byTestId<HTMLButtonElement>('feedback-submit')!
    expect(send.disabled).toBe(true)
    expect(send.textContent).toBe('Submit feedback')
    await act(async () => new Promise((resolve) => setTimeout(resolve, 250)))
    expect(send.textContent).toBe('Submitting…')
    await act(async () => finish({ ticket_id: 'ticket-8', accepted_at: '' }))
    expect(dialog()).toBeNull()
  })

  it('says in a toast that sending failed when the dialog was closed meanwhile', async () => {
    let fail: (error: Error) => void = () => undefined
    submitFeedbackReport.mockReturnValueOnce(new Promise((_, reject) => { fail = reject }))
    await show()
    await type(MESSAGE)
    await submit()
    await act(async () => closeFeedbackDialog())
    await act(async () => fail(new Error('offline')))
    expect(notify.error).toHaveBeenCalledWith('Could not send feedback. Check your connection and try again.')
  })
})
