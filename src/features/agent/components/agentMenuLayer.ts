import { createContext } from 'react'

/**
 * Where the composer's own menus draw: the chat panel's element, outside the composer, whose blurred backdrop (and,
 * in WebKit before 18.4, its size container) would hold a window-placed menu drawn inside it. `null` outside a
 * panel: the menu draws in place.
 */
export const AgentMenuLayer = createContext<HTMLElement | null>(null)
