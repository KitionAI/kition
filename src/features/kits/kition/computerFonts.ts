import type { KitsFontList } from '@/api/generated/kits'
import { resolveApiURL } from '@/services/desktop'
import { runtimeFetch } from '@/services/runtimeAuth'
import { fontsOver } from '@kition/sdk/host'

const lent = fontsOver((path, init) => runtimeFetch(resolveApiURL(`/v1/${path}`), init))

/**
 * The fonts installed on this computer, lent to a kit's editor and engine (Kit UI protocol
 * section 7o) by Kition's runtime (`/v1/kits/fonts`); the web preview, which runs none, lends none.
 * The runtime names a family in every language its font does; the protocol of the `@kition/sdk`
 * that is pinned has one name, the first.
 */
export const COMPUTER_FONTS: typeof lent = {
  ...lent,
  list: async () => {
    const { fontFamilies }: KitsFontList = await lent.list()
    return { fontFamilies: fontFamilies.map(({ fontFamily, localNames: [localName] = [] }) => ({ fontFamily, ...(localName ? { localName } : {}) })) }
  },
}
