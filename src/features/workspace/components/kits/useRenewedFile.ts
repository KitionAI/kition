import { useEffect, useState } from 'react'
import type { TFunction } from 'i18next'
import { useTranslation } from 'react-i18next'
import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import { notify } from '@/lib/notify'
import { renewWorkspaceDocument } from '@/services/desktop'
import earlier from '../../../../../kits/earlier-files.json'

/** The only kind of file that may be another editor's now: the earlier Design wrote `.kdesign` too. */
const mayBeEarlier = (path: string) => path.toLowerCase().endsWith(`.${earlier.written.extension}`)

const fileName = (path: string) => path.split('/').pop() ?? path

/** The name the copy of an earlier design has when no other file has it. */
export const copyName = (path: string) => `${fileName(path).replace(/\.[^.]*$/, '')}.${earlier.is.extension}`

type Made = Awaited<ReturnType<typeof renewWorkspaceDocument>>

const making = new Map<string, Promise<Made>>()

/** Tells the person of the copy of the design `path`, and of versions that did not come with it (`left`). */
function tellCopy(t: TFunction<'workspace'>, path: string, copy: string, left?: string) {
  notify.info(t('kitEditor.earlierDesign', { name: fileName(path), path: fileName(copy) }), { duration: 10_000, ...(left ? { description: left } : {}) })
}

/**
 * The copy of the earlier design `path`. Asked again while it is being made, it answers the same one. When versions stayed
 * with the original the person hears it as soon as the copy is there, whatever tab they look at by then: nothing says it later.
 */
function makeCopy(path: string, t: TFunction<'workspace'>) {
  const under = making.get(path)
  if (under) return under
  const made = renewWorkspaceDocument(path, { make: true })
  making.set(path, made)
  const done = () => making.delete(path)
  void made.then((copy) => {
    if (copy.versions_left) tellCopy(t, path, copy.path, t('kitEditor.earlierVersionsLeft'))
    done()
  }, done)
  return made
}

/** `open`: the editor may open the file. `waiting`: nobody knows yet, or its copy opens. */
export type Renewal = { state: 'open' | 'waiting' } | { state: 'failed'; error: string; isEarlier: boolean; retry: () => void }

type Known = { path: string; attempt: number } & ({ state: 'open' } | { state: 'failed'; error: string; isEarlier: boolean })

/**
 * Whether the editor of the workspace file `path` may open it. A file of the earlier Design never goes to the
 * editor its extension has today, which would show it as an empty page: its `.kmockup` copy opens in this one's
 * place, and the person is told. The copy is made for the person who has the tab in front of them (`active`), never
 * for a tab in the background or one the agent reads. What goes wrong is `failed`, with the file as it was.
 */
export function useRenewedFile(path: string, active: boolean): Renewal {
  const { t } = useTranslation('workspace')
  const [attempt, setAttempt] = useState(0)
  const [known, setKnown] = useState<Known | null>(null)
  const settled = known?.path === path && known.attempt === attempt ? known : null
  const isSettled = settled !== null
  useEffect(() => {
    if (!mayBeEarlier(path) || isSettled) return undefined
    let left = false
    let isEarlier = false
    const renew = async () => {
      isEarlier = (await renewWorkspaceDocument(path)).earlier
      if (left || (isEarlier && !active)) return
      if (!isEarlier) return setKnown({ path, attempt, state: 'open' })
      const made = await makeCopy(path, t)
      if (left) return
      // Another program put today's file there meanwhile.
      if (!made.earlier) return setKnown({ path, attempt, state: 'open' })
      window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT, { detail: { treeOnly: true } }))
      window.dispatchEvent(new CustomEvent('kition:workspace:open-path', { detail: { path: made.path, savedFrom: path } }))
      if (!made.versions_left) tellCopy(t, path, made.path)
    }
    renew().catch((error: unknown) => {
      if (!left) setKnown({ path, attempt, state: 'failed', error: error instanceof Error ? error.message : String(error), isEarlier })
    })
    return () => {
      left = true
    }
  }, [path, active, attempt, isSettled, t])
  if (!mayBeEarlier(path)) return { state: 'open' }
  if (!settled) return { state: 'waiting' }
  if (settled.state === 'open') return { state: 'open' }
  return { state: 'failed', error: settled.error, isEarlier: settled.isEarlier, retry: () => setAttempt(attempt + 1) }
}
