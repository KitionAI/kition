/**
 * Undo, Redo and Select All of the macOS Edit menu (`src-tauri/src/edit_menu.rs` sends them). macOS's own rows act
 * on the text field with the keyboard, which in a document is the kit's hidden one, so its document did not change.
 * The step is pressed in the kit as the key its row shows, which every kit runs on its document. Where nothing takes
 * the key, and in Kition's own fields, the web view runs the step, as macOS does.
 *
 * A key pressed for a row reaches the menu only when the page left it alone, so no step runs twice.
 */
const STEPS: Readonly<Record<string, { command: string; press: KeyboardEventInit }>> = {
  'edit.undo': { command: 'undo', press: { key: 'z', code: 'KeyZ', keyCode: 90 } },
  // The letter is a small one: that is what macOS types while Command is held.
  'edit.redo': { command: 'redo', press: { key: 'z', code: 'KeyZ', keyCode: 90, shiftKey: true } },
  'edit.selectAll': { command: 'selectAll', press: { key: 'a', code: 'KeyA', keyCode: 65 } },
}

/** The document with the keyboard: Kition's own, or that of the frame in it (a kit's) that has it. */
function focusedDocument(): Document {
  let focused: Document = document
  for (;;) {
    const frame = focused.activeElement
    // A frame of another origin keeps its document to itself.
    const inner = frame?.localName === 'iframe' ? (frame as HTMLIFrameElement).contentDocument : null
    if (!inner) return focused
    focused = inner
  }
}

/** Runs the Edit menu's `action` where the keyboard is; false when it is not one of the three. */
export function runEditStep(action: string | undefined): boolean {
  const step = action && Object.hasOwn(STEPS, action) ? STEPS[action] : null
  if (!step) return false
  const target = focusedDocument()
  const view = target.defaultView
  if (view && target !== document) {
    const press = new view.KeyboardEvent('keydown', { ...step.press, metaKey: true, bubbles: true, cancelable: true, composed: true })
    if (!(target.activeElement ?? target).dispatchEvent(press)) return true
  }
  target.execCommand(step.command)
  return true
}
