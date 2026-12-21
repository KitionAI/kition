import { act, createElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const submitFeedbackReport = vi.hoisted(() => vi.fn())
const notify = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }))
const ADA = { status: 'ready', session: { access_token: 'token-1', user_id: 7, user_email: 'ada@example.com' } }
const account = vi.hoisted(() => ({ current: { state: {} as { status: string; session: { access_token: string; user_id: number; user_email: string } | null } } }))

vi.mock('@/services/desktop', () => ({ submitFeedbackReport }))
vi.mock('@/lib/notify', () => ({ notify }))
vi.mock('@/features/account/hooks/useKitionAccount', () => ({ useKitionAccount: () => account.current }))

import { announceKitionSignOut } from '@/features/account/lib/signOut'
import { closeFeedbackDialog, forgetFeedbackDraft, openFeedbackDialog } from '../feedbackDialog'
import { FeedbackDialogHost } from './FeedbackDialog'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const MESSAGE = 'The export button does nothing on a large sheet.'
const ADA_DRAFT = 'kition:feedback:draft:user:7'
const stored = (key = ADA_DRAFT) => JSON.parse(window.localStorage.getItem(key) ?? 'null')
let container: HTMLDivElement
let root: Root | null = null

const dialog = () => document.querySelector<HTMLElement>('[data-testid="feedback-dialog"]')
const byTestId = <T extends HTMLElement>(id: string) => document.querySelector<T>(`[data-testid="${id}"]`)
const buttonNamed = (label: string) =>
  Array.from(document.querySelectorAll<HTMLButtonElement>('button')).find((button) => button.textContent?.trim() === label || button.getAttribute('aria-label') === label)

async function type(value: string) {
  const textarea = byTestId<HTMLTextAreaElement>('feedback-message')!
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')?.set?.call(textarea, value)
    textarea.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

async function typeEmail(value: string) {
  const input = byTestId<HTMLInputElement>('feedback-email')!
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

/** The account changes (signs out, another signs in): the window renders again. */
async function signIn(state: typeof account.current.state) {
  account.current = { state }
  await act(async () => root?.render(createElement(FeedbackDialogHost)))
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
  account.current = { state: ADA }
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
  await act(async () => {
    closeFeedbackDialog()
    forgetFeedbackDraft('user:7')
    forgetFeedbackDraft('user:8')
    forgetFeedbackDraft('anonymous')
  })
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
    expect(stored().message).toBe(MESSAGE)
  })

  it('keeps the draft on this computer when it is closed, and after a reload of the window', async () => {
    await show()
    await type(MESSAGE)
    await act(async () => closeFeedbackDialog())
    expect(stored()).toEqual({ message: MESSAGE })
    await show()
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe(MESSAGE)
  })

  it('takes no screenshots: the feedback service takes text only', async () => {
    await show()
    expect(byTestId('feedback-screenshots')).toBeNull()
    const pasted = new Event('paste', { bubbles: true, cancelable: true })
    Object.defineProperty(pasted, 'clipboardData', { value: { files: [new File(['png'], 'shot.png', { type: 'image/png' })], items: [], types: ['Files', 'text/plain'] } })
    await act(async () => byTestId('feedback-message')!.dispatchEvent(pasted))
    expect(pasted.defaultPrevented).toBe(false)
  })

  it('sends the text and the email only, then closes, forgets the draft and names the ticket in a toast', async () => {
    await show()
    await type(MESSAGE)
    await submit()
    expect(submitFeedbackReport).toHaveBeenCalledWith({ description: MESSAGE, contact_email: 'ada@example.com', access_token: 'token-1' })
    expect(notify.success).toHaveBeenCalledWith('Feedback sent', { description: 'Ticket ID: ticket-7' })
    expect(dialog()).toBeNull()
    expect(window.localStorage.getItem(ADA_DRAFT)).toBeNull()
    await show()
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe('')
  })

  it('keeps the dialog and the draft when sending fails, and says what happened on the dialog', async () => {
    submitFeedbackReport.mockRejectedValueOnce(new Error('status 400: invalid JSON body'))
    await show()
    await type(MESSAGE)
    await submit()
    expect(dialog()).not.toBeNull()
    expect(document.querySelector('[role="alert"]')?.textContent).toBe('The feedback service refused the report (HTTP 400: invalid JSON body).')
    expect(notify.success).not.toHaveBeenCalled()
    expect(stored().message).toBe(MESSAGE)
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
    await act(async () => fail(new Error('timeout: operation timed out')))
    expect(notify.error).toHaveBeenCalledWith('Feedback not sent', {
      description: 'The feedback service did not answer within 15 seconds. Send again in a moment. Your draft is kept.',
    })
  })

  it('sends one report at a time: reopened during a send, Submit stays disabled and the send closes it', async () => {
    let finish: (value: unknown) => void = () => undefined
    submitFeedbackReport.mockReturnValueOnce(new Promise((resolve) => { finish = resolve }))
    await show()
    await type(MESSAGE)
    await submit()
    await act(async () => buttonNamed('Cancel')?.click())
    expect(dialog()).toBeNull()
    await show()
    const send = byTestId<HTMLButtonElement>('feedback-submit')!
    expect(send.disabled).toBe(true)
    await submit()
    expect(submitFeedbackReport).toHaveBeenCalledOnce()
    await act(async () => finish({ ticket_id: 'ticket-9', accepted_at: '' }))
    expect(dialog()).toBeNull()
    expect(window.localStorage.getItem(ADA_DRAFT)).toBeNull()
    expect(notify.success).toHaveBeenCalledWith('Feedback sent', { description: 'Ticket ID: ticket-9' })
  })

  it('keeps the dialog and the draft when the draft changed while it was sent', async () => {
    let finish: (value: unknown) => void = () => undefined
    submitFeedbackReport.mockReturnValueOnce(new Promise((resolve) => { finish = resolve }))
    await show()
    await type(MESSAGE)
    await submit()
    // Another window of Kition shares the draft and changed it meanwhile.
    const changed = { message: `${MESSAGE} It also happens on small sheets.`, email: 'ada@example.com' }
    window.localStorage.setItem(ADA_DRAFT, JSON.stringify(changed))
    await act(async () => window.dispatchEvent(new StorageEvent('storage', { key: ADA_DRAFT, newValue: JSON.stringify(changed) })))
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe(changed.message)
    await act(async () => finish({ ticket_id: 'ticket-10', accepted_at: '' }))
    expect(dialog()).not.toBeNull()
    expect(stored()).toEqual(changed)
    expect(notify.success).toHaveBeenCalledWith('Feedback sent', { description: 'Ticket ID: ticket-10' })
    expect(byTestId<HTMLButtonElement>('feedback-submit')!.disabled).toBe(false)
  })

  it('keeps a newer draft another window stored while the report was sent, before its storage event arrives', async () => {
    let finish: (value: unknown) => void = () => undefined
    submitFeedbackReport.mockReturnValueOnce(new Promise((resolve) => { finish = resolve }))
    await show()
    await type(MESSAGE)
    await submit()
    const changed = { message: `${MESSAGE} It also happens on small sheets.`, email: 'ada@example.com' }
    window.localStorage.setItem(ADA_DRAFT, JSON.stringify(changed))
    await act(async () => finish({ ticket_id: 'ticket-12', accepted_at: '' }))
    expect(stored()).toEqual(changed)
    expect(dialog()).not.toBeNull()
    await act(async () => window.dispatchEvent(new StorageEvent('storage', { key: ADA_DRAFT, newValue: JSON.stringify(changed) })))
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe(changed.message)
  })

  it("shows no outcome of a person's send to the next one, also when the dialog was closed", async () => {
    let finish: (value: unknown) => void = () => undefined
    let fail: (error: Error) => void = () => undefined
    submitFeedbackReport.mockReturnValueOnce(new Promise((resolve) => { finish = resolve }))
    await show()
    await type(MESSAGE)
    await submit()
    await act(async () => closeFeedbackDialog())
    await signIn({ status: 'signed_out', session: null })
    await act(async () => announceKitionSignOut(7))
    await signIn({ status: 'ready', session: { access_token: 'token-2', user_id: 8, user_email: 'bo@example.com' } })
    await act(async () => finish({ ticket_id: 'ticket-13', accepted_at: '' }))
    expect(notify.success).not.toHaveBeenCalled()

    submitFeedbackReport.mockReturnValueOnce(new Promise((_, reject) => { fail = reject }))
    await show()
    await type('Bo writes about the chart colours.')
    await submit()
    await act(async () => closeFeedbackDialog())
    await signIn(ADA)
    await act(async () => fail(new Error('timeout: operation timed out')))
    expect(notify.error).not.toHaveBeenCalled()
  })

  it("never shows a person's draft to the next one: each account and the window without one have their own", async () => {
    await show()
    await type(MESSAGE)
    await signIn({ status: 'signed_out', session: null })
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe('')
    expect(byTestId<HTMLInputElement>('feedback-email')?.value).toBe('')
    await signIn({ status: 'ready', session: { access_token: 'token-2', user_id: 8, user_email: 'bo@example.com' } })
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe('')
    expect(byTestId<HTMLInputElement>('feedback-email')?.value).toBe('bo@example.com')
    await signIn(ADA)
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe(MESSAGE)
  })

  it("forgets the draft of a person who signs out, and keeps a send of theirs out of the next person's dialog", async () => {
    let finish: (value: unknown) => void = () => undefined
    submitFeedbackReport.mockReturnValueOnce(new Promise((resolve) => { finish = resolve }))
    await show()
    await type(MESSAGE)
    await submit()
    expect(byTestId<HTMLButtonElement>('feedback-submit')!.disabled).toBe(true)
    await signIn({ status: 'signed_out', session: null })
    await act(async () => announceKitionSignOut(7))
    expect(window.localStorage.getItem(ADA_DRAFT)).toBeNull()
    await type('Another person writes this message.')
    expect(byTestId<HTMLButtonElement>('feedback-submit')!.disabled).toBe(false)
    await act(async () => finish({ ticket_id: 'ticket-11', accepted_at: '' }))
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe('Another person writes this message.')
    await signIn(ADA)
    expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe('')
  })

  it('keeps an email the person cleared clear, and does not fill in the account email again', async () => {
    await show()
    await typeEmail('')
    await act(async () => closeFeedbackDialog())
    await show()
    expect(byTestId<HTMLInputElement>('feedback-email')?.value).toBe('')
    expect(stored()).toEqual({ message: '', email: '' })
    await type(MESSAGE)
    await submit()
    expect(submitFeedbackReport).toHaveBeenCalledWith({ description: MESSAGE, contact_email: '', access_token: 'token-1' })
  })

  it('keeps the draft in the window and says so when this computer cannot store it, and a send still closes it', async () => {
    const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('QuotaExceededError') })
    try {
      await show()
      await type(MESSAGE)
      expect(dialog()?.textContent).toContain('This computer could not keep your draft')
      await act(async () => closeFeedbackDialog())
      await show()
      expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe(MESSAGE)
      await submit()
      expect(dialog()).toBeNull()
      await show()
      expect(byTestId<HTMLTextAreaElement>('feedback-message')?.value).toBe('')
    } finally {
      setItem.mockRestore()
    }
  })
})
