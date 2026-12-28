import { useEffect, useLayoutEffect, useRef } from 'react'
import { agentUse, hasUnsavedWork, onAgentWrite, setUnseenDocuments } from '@/features/kits/public'
import type { FileTab } from '@/features/workspace/state/tabs'

/** How long a file stays open for the agent after its last call: an agent reads a document in several. */
const IDLE_MS = 60_000
/** How many of them stay open that long, the ones used last: each is a kit's whole editor. */
const KEEP = 3
/** Between two calls on one document; the runtime asks the editor several things for one of the agent's. */
const BETWEEN_CALLS_MS = 5_000
const CHECK_MS = 5_000

/**
 * The files open for an agent alone, in editors the person does not see (`showForAgent`): an agent that
 * only reads a file changes nothing in the window. Each closes once the agent no longer uses it. One the
 * agent changes is shown in a tab, as is one with work not saved, which would be lost with its editor.
 */
export function useAgentUnseenFiles({
  unseenFiles,
  closedByPerson,
  show,
  close,
}: {
  unseenFiles: FileTab[]
  closedByPerson: string[]
  show: (tab: FileTab, options?: { asked?: boolean }) => void
  close: (path: string) => void
}) {
  const latest = useRef({ unseenFiles, show, close })
  latest.current = { unseenFiles, show, close }

  // Before the runtime can ask again which documents are open.
  useLayoutEffect(() => {
    setUnseenDocuments(new Map(unseenFiles.map(({ path }) => [path, { closedByPerson: closedByPerson.includes(path) }])))
  }, [unseenFiles, closedByPerson])

  useEffect(() => onAgentWrite((path) => {
    const written = latest.current.unseenFiles.find((tab) => tab.path === path)
    if (written) latest.current.show(written)
  }), [])

  const any = unseenFiles.length > 0
  useEffect(() => {
    if (!any) return undefined
    const opened = new Map<string, number>()
    const check = () => {
      const now = Date.now()
      const { unseenFiles: files, show: showTab, close: closeFile } = latest.current
      for (const path of opened.keys()) if (!files.some((tab) => tab.path === path)) opened.delete(path)
      const waiting = files.flatMap((tab) => {
        if (!opened.has(tab.path)) opened.set(tab.path, now)
        const use = agentUse(tab.path)
        return use?.running ? [] : [{ tab, used: use !== null, last: use?.last ?? opened.get(tab.path)! }]
      }).sort((one, other) => other.last - one.last)
      waiting.forEach(({ tab, used, last }, index) => {
        if (now - last < (used && index >= KEEP ? BETWEEN_CALLS_MS : IDLE_MS)) return
        if (hasUnsavedWork(tab.path)) showTab(tab, { asked: true })
        else closeFile(tab.path)
      })
    }
    check()
    const timer = setInterval(check, CHECK_MS)
    return () => clearInterval(timer)
  }, [any])
}
