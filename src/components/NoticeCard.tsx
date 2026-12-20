/**
 * NoticeCard: a non-modal card in a corner of the window, for a prompt the person may act on or
 * close (the star prompt, a tip, what is new). It takes no focus and holds no backdrop.
 *
 * Temporary: Tessera has the same component (`NoticeCard` in `@kition/tessera/ui`, since 0.2.6),
 * and Kition pins 0.2.5. The props and behaviour here are Tessera's, so when the pin moves this file
 * is deleted and its imports change to `@kition/tessera/ui`; the look comes from Kition's tokens.
 */
import { useEffect, useId, useRef, type CSSProperties, type ReactNode } from 'react'
import { XIcon } from '@kition/tessera/icons/react'
import { Button, ICON_STROKE, useStrings, type ControlSize, type IconComponent } from '@kition/tessera/ui'
import { cn } from '@/lib/cn'

/** A corner of the window. */
type NoticeCardPlacement = 'bottom-end' | 'bottom-start' | 'top-end' | 'top-start'

/** A button of a NoticeCard. */
type NoticeCardAction = {
  label: ReactNode
  onClick: () => void
  /** Drawn before the label. */
  icon?: IconComponent
  /** Its work runs: a spinner in place of the icon, and the button does nothing until it ends. */
  busy?: boolean
}

type NoticeCardProps = {
  title: ReactNode
  /** The body under the title. */
  children?: ReactNode
  /** Drawn before the title. */
  icon?: IconComponent
  /** The main action, as a primary button. */
  primary?: NoticeCardAction
  /** A second action, as a secondary button before the primary one. */
  secondary?: NoticeCardAction
  /** Shows a close button, and Escape calls it (unless something else took the key, or an IME is composing). */
  onClose?: () => void
  /** The corner it sits in. */
  placement?: NoticeCardPlacement
  /**
   * Its distance in px from the window's edges: one number for both, or `{ x, y }` (y from the top
   * or bottom edge, x from the side), so a host keeps it clear of the tab strip or a status bar.
   */
  offset?: number | { x?: number; y?: number }
  /** The size of its buttons, on the control scale. */
  size?: ControlSize
  className?: string
  testId?: string
}

const DEFAULT_OFFSET = 16

/**
 * A non-modal card in a corner of the window (bottom right by default): a title, a body, a primary
 * and a secondary action, and a close button. It is a `complementary` landmark named by its title.
 */
export function NoticeCard({ title, children, icon: Icon, primary, secondary, onClose, placement = 'bottom-end', offset = DEFAULT_OFFSET, size = 'sm', className, testId }: NoticeCardProps) {
  const t = useStrings()
  const titleId = useId()
  const close = useRef(onClose)
  close.current = onClose
  const closable = Boolean(onClose)

  useEffect(() => {
    if (!closable) return undefined
    // On the window as the key bubbles, so a menu, a dialog or a field that took Escape first
    // (`preventDefault`) keeps it, and a key that ends an IME composition is the IME's.
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || event.keyCode === 229) return
      close.current?.()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [closable])

  const x = typeof offset === 'number' ? offset : (offset.x ?? DEFAULT_OFFSET)
  const y = typeof offset === 'number' ? offset : (offset.y ?? DEFAULT_OFFSET)
  const [block, inline] = placement.split('-') as ['top' | 'bottom', 'start' | 'end']
  const style: CSSProperties = { [block]: y, [inline === 'end' ? 'insetInlineEnd' : 'insetInlineStart']: x }

  return (
    <section
      role="complementary"
      aria-labelledby={titleId}
      className={cn(
        'fixed z-50 box-border flex w-[340px] max-w-[calc(100vw-32px)] flex-col gap-2 rounded-xl border border-border bg-popover py-3.5 pl-4 pr-3.5 text-sm text-popover-foreground shadow-floating',
        className,
      )}
      data-placement={placement}
      style={style}
      data-testid={testId}
    >
      <div className="flex items-start gap-2">
        {Icon ? <Icon className="mt-0.5 flex-none text-primary" size={16} strokeWidth={ICON_STROKE} aria-hidden="true" /> : null}
        <div id={titleId} className="min-w-0 flex-1 font-semibold">
          {title}
        </div>
        {onClose ? (
          <button
            type="button"
            className="-mr-1 -mt-1 inline-flex flex-none rounded-lg p-1 text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring"
            aria-label={t('close')}
            onClick={onClose}
            data-testid={testId ? `${testId}-close` : undefined}
          >
            <XIcon size={14} strokeWidth={ICON_STROKE} aria-hidden="true" />
          </button>
        ) : null}
      </div>
      {children ? <div className="text-[13px] leading-normal text-muted-foreground">{children}</div> : null}
      {primary || secondary ? (
        <div className="mt-1 flex justify-end gap-2">
          {secondary ? <ActionButton action={secondary} variant="secondary" size={size} testId={testId ? `${testId}-secondary` : undefined} /> : null}
          {primary ? <ActionButton action={primary} variant="primary" size={size} testId={testId ? `${testId}-primary` : undefined} /> : null}
        </div>
      ) : null}
    </section>
  )
}

function ActionButton({ action, variant, size, testId }: { action: NoticeCardAction; variant: 'primary' | 'secondary'; size: ControlSize; testId?: string }) {
  const { label, onClick, icon: Icon, busy } = action
  return (
    <Button
      variant={variant}
      size={size}
      loading={busy}
      aria-disabled={busy || undefined}
      onClick={() => {
        if (!busy) onClick()
      }}
      data-testid={testId}
    >
      {Icon && !busy ? <Icon size={16} strokeWidth={ICON_STROKE} aria-hidden="true" /> : null}
      {label}
    </Button>
  )
}
