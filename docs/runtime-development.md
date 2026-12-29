# Runtime Development

The Kition runtime is the Rust workspace under `crates/`. The desktop shell in
`src-tauri/` links `kition-api` and runs it inside the app process: the runtime
serves its HTTP API on `127.0.0.1` from a dedicated thread and is restarted
when the user switches workspace folders. All windows are one app process, and
each has a runtime of its own with its own port, token and data folder
(`src-tauri/src/windows.rs`). There is no separate runtime binary to download
or pin.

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
| `kition-core` | Configuration, errors, events, time, runtime info, and a new file on a disk without an exclusive rename. |
| `kition-http` | Auth, CORS and loopback `Host` checks, extractors. |
| `kition-store` | The SQLite database, schema, and migrations. |
| `kition-ai` | Model providers (OpenAI Responses, OpenAI Chat Completions and Anthropic Messages), streaming, retries, and image generation. |
| `kition-agent` | Agent sessions, the streamed agent turn, its tools, the execution policy, MCP servers, and agents installed on the user's computer (`src/external/`). |
| `kition-workspace` | The workspace's manifest and object store. |
| `kition-workspacestorage` | The workspace's AI chats, kept in its folder (see below). |
| `kition-time` | Millisecond timestamps, without runtime dependencies (re-exported by `kition-core`). |
| Other crates | Desktop features. |

## Agents on the user's computer

A session is answered by Kition Agent (the harness loop on the configured models) or by an agent
the user installed and signed in to, named when the session is created (`agent`) and kept for its
life. `crates/kition-agent/src/external/` drives Codex through its App Server (`codex app-server`,
one thread per session) and Gemini (`agy acp`) and Grok (`grok agent stdio`) over the Agent Client
Protocol, version 1; `turn.rs` writes every protocol's turn the same way. Claude Code, and Codex's
own command line, run in a pseudo-terminal instead (`terminal.rs`, routes in `src/terminals.rs`,
contract `agent-terminal.schema.json`): the user types there, their approvals stay there, and Kition
only streams the output and passes keys through. Since nothing typed there says which document is
open, the window reports it (`POST .../terminal/document`) and the agent reads it from the session's
own MCP server (`kition-context` at `POST /agent/sessions/{id}/mcp`, tool `open_document`,
`src/context.rs`). It reaches the kit tools at the session's own `POST /agent/sessions/{id}/mcp/kits`
(`src/terminals.rs`), as an agent of the session's own (so one session's undo never takes back
another's edit), which logs each kit write as `tool/call` when it starts and `tool/result` with the
receipt (or error) when it ends, in a turn opened at the first write and ended when the terminal
exits, after the writes under way and before the `exit` line; the window's changes card reads them
from the log. One process per session, started by absolute path (never
through the user's shell, so an alias cannot change its flags) with the login shell's `PATH`, its
stderr appended to `logs/agents/<agent>.log` next to the database. Its updates are written to the
same session log as Kition Agent's turns, so the renderer reads both the same way; its permission
requests wait for `POST /agent/sessions/{id}/approvals`, and `POST /agent/sessions/{id}/cancel`
stops a turn of either kind. Kition never reads or stores an external agent's credentials; it hands
the agent Kition's kit tools as an MCP server over loopback HTTP, with a token of that session that
opens `POST <api prefix>/mcp/kits`, its own kit route and its own context server, nothing else (`ScopedTokens` in
`crates/kition-http/src/gate.rs`), revoked when the session is deleted. The contract is
`contracts/runtime/agent-agents.schema.json`; `tests/external_live.rs` (ignored by default) opens a
real session (or Codex thread) with each installed agent without sending a prompt.
`POST /agent/agents/{id}/check` does the same for Settings (a Codex thread it opens is ephemeral, so
it stays out of the person's Codex history; a terminal agent runs `--version`).

The workspace holds documents, not code, so an agent on this computer reads and changes a kit's
file only through that kit's tools on the MCP server, never as bytes. Three layers keep it there.
First, every agent gets the same instructions from `external/guide.rs` (the kits, their
extensions and tool prefixes, which tool for which job, never unzip or write such a file), where
it reads instructions: Codex as `developerInstructions` and, every turn, as `additionalContext`
of kind `application` (a model's collaboration-mode text can replace the first, not the second);
Grok as `_meta.rules` on `session/new`; Antigravity as `_meta.antigravity.systemPrompt.append`;
another ACP agent before its first prompt; Claude Code with `--append-system-prompt`; Codex's
command line as `developer_instructions`. Each chat message then names the open and mentioned
documents with their kit's tools (`buildExternalAgentPromptContext`), and only images go with it.
Second, Codex's thread is read-only, skips the folder's `AGENTS.md`, and lists Kition's MCP tools
directly (`omit_tools_from: ["code_mode", "deferred"]`; Codex otherwise hides them behind its tool
search); its edit of a kit file is declined without asking, any other edit asks the person. An
ACP or terminal agent decides itself what it writes, so for those the instructions are all Kition
has. Third, the open editor reloads a file that changed on disk, or asks when it has changes of
its own.

Where the app has no headless kit, a kit's tools work only on a file open in its editor. For a call
on another file the runtime has a window open it where the person does not see it (`unseen_opener`,
`workspace/openDocument` with `unseen`), so an agent that reads a file changes nothing on the
screen. What the agent changes gets a tab, which comes to the front only when no other is open; a
file the person closed gets none. Every
agent on this computer also gets the session's own server (`kition-context`, `src/context.rs`):
`new_document` picks a free name of an extension a kit creates and sends `workspace/newDocument`
(the window makes the file with the kit's engine, a new file only, then opens it), and
`show_document` sends `workspace/openDocument` for an existing one the person should see; the
windows on the runtime bridge do so in their tab (`useRuntimeOpenRequests`; the stream is open while
the workspace has a chat or a kit editor), and both answer once the kit editor has the file. For a
file the person closed `show_document` says so and shows nothing, unless the agent passes `asked`:
the person asked to see it. Kition Agent has `show_document` among its kit tools
too, and a kit tool's refusal of a file no editor opens names it (`KitManager::with_opener`).
Codex's own document plugins are switched off in its Kition thread.

## Chats in the workspace folder

The database holds the chats of every workspace; the folder of a workspace holds its own, so that it
brings them along when it is synced, moved, or opened after the database was lost. A chat has a
random id (`agent_sessions.chat_id`; the row's number is this computer's only) and a folder of that
name, `.kition/agents/<chat id>/`. In it each computer writes `<computer>.jsonl`, the chat as it has
it, and `<computer>.deleted`, the mark of a deletion, and changes no file with another name. Only the
computer where the person deletes a chat also removes the others' whole logs that the mark covers.
`crates/kition-workspacestorage` reads them all and works out the chats: `src/history.rs` (when two
histories are one chat, and which ids they get), `src/files.rs` (the format), `src/state.rs` (one
look: the database, then the logs, the marks, and what is to go; and which rows are this workspace's).
The rules to keep when you change it:

- What cannot be read is no reason to write or to remove: a log that is not read whole stays, also in a
  deleted chat's folder. Only the computer where the person deleted the chat removes its own when that
  was cut. A mark counts word for word or not at all. A file of a newer format closes the chat's folder.
- A log is written over, or removed because its chat has another folder now, only when that chat is all
  there; else it is put aside.
- A log that has not come to the event that parts its chat from another is no chat yet. What
  contradicts itself, or is larger than `LARGEST`, is left out and said once.
- A file is written beside its place under a drawn name, and takes it only while the file there is the
  one that was read. When it is not, or anything else is unsure, the chat waits for the next look.
- No link is followed, and a folder that is not the workspace any more is not looked at.
- A chat whose turn runs is added to when the turn has ended, and the chats that parted from it wait
  with it: they get their ids together. A deletion does not wait. Who needs a chat to stay takes its
  turn (`Agent::hold_turn`) before reading its row.
- Events taken from a file are numbered on without holes: the page waits for a number that is missing.
- Raise `FORMAT` when an older version would misread the files.
- A deletion empties the row and its log at once (`kition_store::chats`); triggers refuse what a
  running turn still writes. An unused chat that nobody asked to delete goes with
  `DELETE /agent/sessions/{id}?unused=true`, without a mark.
- The runtime looks once more before it stops, for a few seconds at most; the next start does the rest.
- The title a person gives and the pin have a time each; `PATCH /agent/sessions/{id}` sets them
  (`contracts/runtime/agent-sessions.schema.json`). What an earlier version kept has none, so any other
  counts before it.

`tests/computers.rs` runs two and three computers with a sync client that brings files late and in
part; its random runs have fixed seeds, and a failure names the seed. What a deletion may take is written
down there before the code is asked, so that the runs do not judge the code by itself.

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
