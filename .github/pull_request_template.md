## Summary

Describe the user-visible change and why it is useful.

## Screenshots

- Add screenshots or a screen recording for changed UI behavior.
- If there is no visual change, write `No visual change`.

## Verification

- [ ] `pnpm -s typecheck && pnpm -s lint` exits 0
- [ ] Focused unit or component tests of the changed surface
- [ ] Added or updated a regression test, or explained why one was not needed
- [ ] The CI run (`.github/workflows/ci.yml`: the full checks and tests) is green

List the exact commands that were run and note any platform-specific coverage.

## AI Review

If an AI coding agent contributed, summarize its review of:

- user-visible behavior and copy accuracy;
- macOS, Windows, Linux, web-preview, and desktop shell differences;
- runtime contracts in `contracts/runtime/`, renderer mocks, and runtime crates;
- performance and accessibility risks;
- English-only content, branding, and portable paths.

If no AI coding agent contributed, write `Not applicable`.

## Security Review

Summarize the applicable input, path, credential, account, network, dependency,
update, IPC, external URL, and destructive-action risks reviewed.

## Release Boundary

- [ ] No credentials, signing keys, host-specific paths, or generated local data are included.
- [ ] Runtime behavior changes update the contract, the renderer mock, and the runtime together.
- [ ] This pull request does not include an unrequested version bump, tag, or release action.
