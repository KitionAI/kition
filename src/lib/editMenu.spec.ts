// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'

import { runEditStep } from './editMenu'

/** Gives `page` an `execCommand`, which the test's page has none of. */
function editing(page: Document) {
  const execCommand = vi.fn<(command: string) => boolean>(() => true)
  Object.defineProperty(page, 'execCommand', { value: execCommand, configurable: true })
  return execCommand
}

/** A kit's frame whose hidden text field has the keyboard; `takes` answers whether the kit runs a key on its document. */
function kitFrame(takes: (event: KeyboardEvent) => boolean) {
  const frame = document.body.appendChild(document.createElement('iframe'))
  const page = frame.contentDocument!
  const field = page.body.appendChild(page.createElement('textarea'))
  const pressed: KeyboardEvent[] = []
  frame.contentWindow!.addEventListener('keydown', (event) => {
    pressed.push(event)
    if (takes(event)) event.preventDefault()
  })
  frame.focus()
  field.focus()
  return { page, field, pressed, execCommand: editing(page) }
}

afterEach(() => {
  document.body.innerHTML = ''
  Reflect.deleteProperty(document, 'execCommand')
})

describe('the steps of the Edit menu', () => {
  it.each([
    ['edit.undo', { key: 'z', code: 'KeyZ', shiftKey: false }],
    ['edit.redo', { key: 'z', code: 'KeyZ', shiftKey: true }],
    ['edit.selectAll', { key: 'a', code: 'KeyA', shiftKey: false }],
  ])('%s is pressed once in the kit, which runs it on its document', (action, key) => {
    const own = editing(document)
    const kit = kitFrame(() => true)
    expect(runEditStep(action)).toBe(true)
    expect(kit.pressed).toHaveLength(1)
    expect(kit.pressed[0]).toMatchObject({ ...key, metaKey: true, ctrlKey: false, altKey: false })
    expect(kit.pressed[0].target).toBe(kit.field)
    expect(kit.execCommand).not.toHaveBeenCalled()
    expect(own).not.toHaveBeenCalled()
  })

  it.each([['edit.undo', 'undo'], ['edit.redo', 'redo'], ['edit.selectAll', 'selectAll']])(
    '%s runs once in the field with the keyboard when the kit leaves the key alone',
    (action, command) => {
      const own = editing(document)
      const kit = kitFrame(() => false)
      runEditStep(action)
      expect(kit.pressed).toHaveLength(1)
      expect(kit.execCommand.mock.calls).toEqual([[command]])
      expect(own).not.toHaveBeenCalled()
    },
  )

  it("runs in a field of Kition's own, and presses no key there", () => {
    const own = editing(document)
    const kit = kitFrame(() => true)
    const field = document.body.appendChild(document.createElement('input'))
    const heard = vi.fn()
    field.addEventListener('keydown', heard)
    field.focus()
    runEditStep('edit.selectAll')
    expect(own.mock.calls).toEqual([['selectAll']])
    expect(heard).not.toHaveBeenCalled()
    expect(kit.pressed).toEqual([])
    expect(kit.execCommand).not.toHaveBeenCalled()
  })

  it('leaves every other action of the menu alone', () => {
    const own = editing(document)
    for (const action of ['file.saveAs', 'edit.copy', 'toString', '', undefined]) expect(runEditStep(action)).toBe(false)
    expect(own).not.toHaveBeenCalled()
  })
})
