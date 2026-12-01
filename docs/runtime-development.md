# Runtime Development

The Kition runtime is the Rust workspace under `crates/`. The desktop shell in
`src-tauri/` links `kition-api` and runs it inside the app process: the runtime
serves its HTTP API on `127.0.0.1` from a dedicated thread and is restarted
when the user switches workspace folders. There is no separate runtime binary
to download or pin.

## Start the desktop client

From the repository root:

```bash
pnpm install --frozen-lockfile
pnpm dev
```

`pnpm dev` runs `tauri dev`, which compiles the shell together with the
runtime crates.

## Crate layout

| Crate | Responsibility |
| --- | --- |
| `kition-api` | Dependency setup, route assembly, and the standalone `kition-api` binary used by inspection scripts. |
| `kition-core` | Configuration, errors, events, time, and runtime info. |
| `kition-http` | Auth, CORS and loopback `Host` checks, extractors. |
| `kition-store` | The SQLite database, schema, and migrations. |
| `kition-ai` | Model providers (OpenAI Responses and Anthropic Messages), streaming, retries, and image generation. |
| `kition-agent` | Agent sessions, the streamed agent turn, its tools, the execution policy, and MCP servers. |
| `kition-time` | Millisecond timestamps, without runtime dependencies (re-exported by `kition-core`). |
| Other crates | Desktop features and workspace storage. |

## Checks

```bash
pnpm check:desktop
```

This runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`,
and `cargo test --workspace`.

## Rules

- The local API binds to `127.0.0.1` only and rejects requests whose `Host`
  header is not loopback. Every request carries the per-launch token in the
  `Kition-Token` header or is a signed URL (`/_signed/...`) made with it; anything
  else gets `401` before routing. Only a short, tested list of routes stays open
  (the health probe and the portal sign-in callback); see
  `crates/kition-http/src/gate.rs`.
- Contracts in `contracts/runtime/` describe what the renderer relies on.
  Change the contract, the renderer, and the runtime together.
- Secrets never enter the repository. Signing keys, updater keys, and portal
  credentials live in CI secrets or on the developer's machine.
- Agent tools that touch the network or the shell must keep their guards:
  public-address checks for web reads, and the execution policy for commands.
