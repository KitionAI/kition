import type { PointerEvent as ReactPointerEvent } from 'react'
import { useCallback, useEffect, useState } from 'react'
import {
  clampAgentSidebarWidth,
  clampWorkspaceSidebarWidth,
  readAgentSidebarWidth,
  readWorkspaceSidebarWidth,
  writeAgentSidebarWidth,
  writeWorkspaceSidebarWidth,
} from '@/features/workspace/lib/workspacePersistence'
import type { WorkspaceMediaKind } from '@/features/workspace/lib/workspace'
import { startPaneResize } from '@/features/workspace/lib/paneResize'

type WorkspaceSidebarSection = 'private' | WorkspaceMediaKind
export function useWorkspaceChrome() {
  const [workspaceSidebarWidth, setWorkspaceSidebarWidth] = useState(() => readWorkspaceSidebarWidth())
  const [agentSidebarWidth, setAgentSidebarWidth] = useState(() => readAgentSidebarWidth())
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false)
  const [workspaceMenuOpen, setWorkspaceMenuOpen] = useState(false)
  const [sidebarSectionsExpanded, setSidebarSectionsExpanded] = useState<Record<WorkspaceSidebarSection, boolean>>({
    private: true,
    images: false,
    videos: false,
  })

  const effectiveSidebarWidth = sidebarCollapsed ? 0 : workspaceSidebarWidth

  useEffect(() => {
    document.documentElement.style.setProperty(
      '--app-sidebar-width',
      `${effectiveSidebarWidth}px`,
    )
    document.documentElement.dataset.sidebarCollapsed = sidebarCollapsed
      ? 'true'
      : 'false'
  }, [effectiveSidebarWidth, sidebarCollapsed])

  const toggleSidebarCollapsed = useCallback(() => {
    setSidebarCollapsed((current) => !current)
  }, [])

  const toggleSidebarSection = useCallback((section: WorkspaceSidebarSection) => {
    setSidebarSectionsExpanded((current) => ({
      ...current,
      [section]: !current[section],
    }))
  }, [])

  // A drag writes the width to CSS custom properties once per frame (no React render per move);
  // the state and the stored width change once, when the pointer is released.
  const handleWorkspaceSidebarResize = useCallback((event: ReactPointerEvent<HTMLButtonElement>) => {
    startPaneResize(event, {
      startWidth: workspaceSidebarWidth,
      direction: 1,
      clamp: clampWorkspaceSidebarWidth,
      apply: (width, handle) => {
        const value = `${width}px`
        document.documentElement.style.setProperty('--app-sidebar-width', value)
        handle.closest<HTMLElement>('.document-workspace')?.style.setProperty('--app-sidebar-width', value)
      },
      commit: (width) => {
        setWorkspaceSidebarWidth(width)
        writeWorkspaceSidebarWidth(width)
      },
    })
  }, [workspaceSidebarWidth])

  const handleAgentSidebarResize = useCallback((event: ReactPointerEvent<HTMLElement>) => {
    startPaneResize(event, {
      startWidth: agentSidebarWidth,
      direction: -1,
      clamp: clampAgentSidebarWidth,
      apply: (width, handle) => {
        const value = `${width}px`
        const root = document.documentElement
        if (root.style.getPropertyValue('--workspace-agent-sidebar-width')) {
          root.style.setProperty('--workspace-agent-sidebar-width', value)
        }
        handle.closest<HTMLElement>('.document-workspace')?.style.setProperty('--workspace-agent-sidebar-width', value)
      },
      commit: (width) => {
        setAgentSidebarWidth(width)
        writeAgentSidebarWidth(width)
      },
    })
  }, [agentSidebarWidth])

  /** The resizer's ← and →: AI Chat `delta` px wider (or narrower), kept within its range. */
  const resizeAgentSidebarBy = useCallback((delta: number) => {
    const width = clampAgentSidebarWidth(agentSidebarWidth + delta)
    if (width === agentSidebarWidth) return
    setAgentSidebarWidth(width)
    writeAgentSidebarWidth(width)
  }, [agentSidebarWidth])

  return {
    agentSidebarWidth,
    effectiveSidebarWidth,
    handleAgentSidebarResize,
    handleWorkspaceSidebarResize,
    resizeAgentSidebarBy,
    setSidebarSectionsExpanded,
    setWorkspaceMenuOpen,
    sidebarCollapsed,
    sidebarSectionsExpanded,
    toggleSidebarCollapsed,
    toggleSidebarSection,
    workspaceMenuOpen,
    workspaceSidebarWidth,
  }
}
