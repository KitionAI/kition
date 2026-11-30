/**
 * Proxy configuration that the desktop shell owns and propagates to:
 *   1. The renderer web view (applied when the window opens)
 *   2. The runtime process (via `HTTPS_PROXY` / `HTTP_PROXY` / `NO_PROXY` env vars)
 *   3. The updater's HTTP client
 *
 * The password is stored in the desktop secure store (a file under the data
 * directory, protected by OS user permissions), the rest in
 * `<data_dir>/proxy.json`. Renderer never sees the raw password — `hasPassword`
 * is a derived boolean for the form's "stored" affordance.
 */
export type DesktopProxyScheme = 'http' | 'https' | 'socks5' | 'socks5h'

export interface DesktopProxyConfig {
  enabled: boolean
  scheme: DesktopProxyScheme
  host: string
  port: number
  username: string
  /** Comma- or whitespace-separated host suffixes that should bypass the proxy. */
  noProxy: string
}

export interface DesktopProxyState extends DesktopProxyConfig {
  /** True when a password is currently persisted in SecureStore. */
  hasPassword: boolean
}

export interface DesktopProxySavePayload extends DesktopProxyConfig {
  /**
   * Three-way semantics:
   *   - undefined: don't touch the stored password
   *   - '': delete the stored password
   *   - non-empty: replace with this value
   */
  password?: string
}

export interface DesktopProxyTestResult {
  ok: boolean
  latencyMs?: number
  message?: string
}

export function createDefaultDesktopProxyConfig(): DesktopProxyConfig {
  return {
    enabled: false,
    scheme: 'http',
    host: '',
    port: 0,
    username: '',
    noProxy: 'localhost, 127.0.0.1, ::1',
  }
}

export function createDefaultDesktopProxyState(): DesktopProxyState {
  return { ...createDefaultDesktopProxyConfig(), hasPassword: false }
}

