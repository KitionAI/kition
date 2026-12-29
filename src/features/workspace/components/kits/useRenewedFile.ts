import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { WORKSPACE_RELOAD_EVENT } from '@/api/invalidation'
import { notify } from '@/lib/notify'
import { renewWorkspaceDocument } from '@/services/desktop'
import earlier from '../../../../../kits/earlier-files.json'

/** The only kind of file that may be another editor's now: the earlier Design wrote `.kdesign` too. */
const mayBeEarlier = (path: string) => path.toLowerCase().endsWith(`.${earlier.written.extension}`)

const renewing = new Map<string, Promise<string>>()

/** The file to open for `path`. Asked again while it is being made, it answers the same file. */
function renew(path: string) {
  const under = renewing.get(path)
  if (under) return under
  // The editor says itself why it cannot open the file.
  const renewal = renewWorkspaceDocument(path).catch(() => path)
  renewing.set(path, renewal)
  void renewal.finally(() => renewing.delete(path))
  return renewal
}

/**
 * Whether the editor of the workspace file `path` may open it. A file of the earlier Design becomes a
 * `.kmockup` file first, which opens in this one's place; the person is told.
 */
export function useRenewedFile(path: string) {
  const { t } = useTranslation('workspace')
  const [checked, setChecked] = useState('')
  useEffect(() => {
    if (!mayBeEarlier(path)) return undefined
    let left = false
    void renew(path).then((renewed) => {
      if (left) return
      if (renewed === path) {
        setChecked(path)
        return
      }
      window.dispatchEvent(new CustomEvent(WORKSPACE_RELOAD_EVENT, { detail: { treeOnly: true } }))
      window.dispatchEvent(new CustomEvent('kition:workspace:open-path', { detail: { path: renewed, savedFrom: path } }))
      const name = (file: string) => file.split('/').pop() ?? file
      notify.info(t('kitEditor.earlierDesign', { name: name(path), path: name(renewed) }), { duration: 10_000 })
    })
    return () => {
      left = true
    }
  }, [path, t])
  return !mayBeEarlier(path) || checked === path
}
