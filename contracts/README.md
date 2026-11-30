# Contracts

JSON schemas of the interfaces Kition Desktop uses.

- `runtime/`: the runtime's HTTP API that the renderer calls, and the Kition account session.
  `pnpm run contracts:generate` writes one TypeScript module per schema to `src/api/generated/`;
  `pnpm run check:contracts` fails when that output is stale. Update a schema together with the
  renderer, its mock and the runtime code that depend on it.
- `kit/`: the kit schemas (`kit.json`, the Kit Process Protocol, the kits service and the MCP
  tools), copied from kition-sdk by `node scripts/sync-kit-host.mjs`; `pnpm check:kit-host` fails
  when the copies drift. Change them in kition-sdk, not here.

## Account session

`runtime/account-session.schema.json` defines the public desktop contract consumed by Kition. The
private account and billing service owns authentication, plan entitlements, the credit ledger, and
hosted-model routing.

All account timestamps use Unix milliseconds encoded as JSON integers. The desktop contract does
not accept formatted timestamp strings.

The desktop client may persist the complete session in secure storage, but it must never display
access tokens, refresh tokens, token prefixes, or internal session identifiers. Customer-facing
account surfaces consume only identity, plan, subscription, credit, and action URL fields.

All action URLs are optional. The client validates their protocol before opening them and uses
public Kition fallbacks where the product already has a documented destination.

### Hosted authorization page

The desktop client starts the existing portal connection flow and opens the returned
`authorize_url` in the system browser. All credential entry belongs to that hosted HTTPS page; the
desktop client must never render, receive, persist, or log an account password.

The hosted authorization page should present sign-in methods in this order:

1. GitHub as a primary sign-in option.
2. Google as a primary sign-in option.
3. Existing account and administrator-issued password as a lower-emphasis, infrequently used
   fallback.

The password fallback authenticates existing accounts only. Passwords are provisioned or rotated by
administrators in the private account service. The hosted page must not expose registration,
account creation, password creation, or self-service password reset. On success, it completes the
existing desktop connection session; the desktop continues polling the connect-result endpoint and
stores only the returned account session.
