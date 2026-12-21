import { useId } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowRightIcon as ArrowRight, CircleIcon as Circle } from '@kition/tessera/icons/react'
import { Button } from '@kition/tessera/ui'
import { setChecklistHidden } from '@/services/desktopState'
import { showsChecklistOnHome } from './checklistModel'
import { useGoToChecklistItem } from './checklistNavigation'
import { useChecklistProgress } from './useChecklistProgress'

/**
 * The Getting Started checklist on the workspace's home (no tab open): the items still to do, each
 * taking the person where it is done, the progress, and Hide checklist. Nothing shows once every
 * item is done or the person hid it (Settings › Help & feedback and Help › Reopen Onboarding show it again).
 */
export function GettingStartedChecklist() {
  const { t } = useTranslation('workspace')
  const progress = useChecklistProgress()
  const goTo = useGoToChecklistItem()
  const headingId = useId()
  if (!showsChecklistOnHome(progress)) return null
  // A hide that was not stored leaves the card where it is, so the person sees it did not work.
  const hide = () => {
    setChecklistHidden(true).catch((error: unknown) => console.warn('[checklist] could not hide the checklist', error))
  }
  const { done, total, remaining } = progress
  return (
    <section className="getting-started-checklist" aria-labelledby={headingId} data-testid="getting-started-checklist">
      <header className="getting-started-checklist__head">
        <div className="getting-started-checklist__heading">
          <h2 id={headingId}>{t('checklist.title')}</h2>
          <span className="getting-started-checklist__count">{t('checklist.progress', { done, total })}</span>
        </div>
        <Button size="sm" variant="ghost" onClick={hide} data-testid="getting-started-checklist-hide">
          {t('checklist.hide')}
        </Button>
      </header>
      <div
        className="getting-started-checklist__bar"
        role="progressbar"
        aria-label={t('checklist.title')}
        aria-valuemin={0}
        aria-valuemax={total}
        aria-valuenow={done}
        aria-valuetext={t('checklist.progress', { done, total })}
      >
        <span style={{ width: `${Math.round((done / total) * 100)}%` }} />
      </div>
      <ul className="getting-started-checklist__items">
        {remaining.map((item) => (
          <li key={item.id}>
            <Button
              variant="ghost"
              className="getting-started-checklist__item"
              onClick={() => goTo(item.id)}
              data-testid={`getting-started-item-${item.id}`}
            >
              <Circle className="getting-started-checklist__mark" aria-hidden="true" />
              <span className="getting-started-checklist__copy">
                <strong>{t(`checklist.items.${item.id}.title`)}</strong>
                <span>{t(`checklist.items.${item.id}.description`)}</span>
              </span>
              <ArrowRight className="getting-started-checklist__go" aria-hidden="true" />
            </Button>
          </li>
        ))}
      </ul>
    </section>
  )
}
