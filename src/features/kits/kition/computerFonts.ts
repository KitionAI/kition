import { resolveApiURL } from '@/services/desktop'
import { runtimeFetch } from '@/services/runtimeAuth'
import { fontsOver } from '@kition/sdk/host'

/**
 * The fonts installed on this computer, lent to a kit's editor and engine (Kit UI protocol
 * section 7o) by Kition's runtime (`/v1/kits/fonts`); the web preview, which runs none, lends none.
 */
export const COMPUTER_FONTS = fontsOver((path, init) => runtimeFetch(resolveApiURL(`/v1/${path}`), init))
