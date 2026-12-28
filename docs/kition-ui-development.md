# Kition UI Development Guide

This document defines the front-end structure and coding rules for the Kition client.

## Architecture

Use the following directory responsibilities consistently:

```text
src/
  app/          App entry, shell layout, global styles, top-level routing
  components/   Shared presentational UI building blocks
  features/     Product features grouped by domain
  api/          HTTP client wrappers
  services/     Runtime integration, desktop helpers, side-effect services
  lib/          Shared low-level utilities
  types/        Shared TypeScript types
```

Shared controls come from Kition Tessera (see [Kition Tessera](#kition-tessera) below), and kit
editors live in the kits' own repositories, shipped as packages in `public/kits/<kit>-ui/`
([kits.md](kits.md)). Kition has no source packages of its own.

Editor workspace layout should follow a consistent chrome:

- topbar: workspace switcher, status, view actions, export actions
- sidebar: document tree, create entrypoint, media sections, AI entrypoint
- tab strip: open document, table, agent, and gallery tabs
- editor pane: tabs, contextual alerts, active editor surface

Recommended ownership for editor chrome:

- `src/features/workspace/components/WorkspaceTopbar.tsx`
- `src/features/workspace/components/WorkspaceSidebar.tsx`
- `src/features/workspace/components/WorkspaceTabStrip.tsx`
- `src/features/workspace/components/WorkspaceEditorPane.tsx`
- `src/features/workspace/components/WorkspaceTree.tsx`
- `src/features/workspace/components/WorkspaceMediaPanel.tsx`

Recommended ownership for editor content panes:

- `src/features/workspace/components/kits/KitFilePane.tsx`

Current feature split:

- `src/features/agent`: AI chat, agent execution timeline, model selection, and agent-only interaction flows
- `src/features/kits`: kit editors in `KitFrame` and their host (see [kits.md](kits.md)); tables are `.ktable` files the Table kit edits in its own editor, boards `.kboard` files the Board kit edits, and notes `.md` files the Note kit edits
- `src/features/workspace`: editor chrome, workspace navigation, tabs, tree, and media navigation
- `src/features/settings`: desktop settings surfaces

## Naming

- Use `Workspace*` for editor shell, navigation, tabs, tree, and layout chrome.
- Use `Kit*` for kit frames, kit editors, and their host.
- Use `Agent*` for AI chat, orchestration panels, and agent-specific execution UI.
- Do not add new catch-all `data/` UI directories.
- Do not reintroduce `src/react`; React is the implementation, not a domain boundary.
- Prefer domain-first names over technology-first names.

Examples:

- `KitFrame.tsx`
- `WorkspaceSidebar.tsx`
- `DocumentExportDialog.tsx`
- `DesktopSettingsPage.tsx`

## File Placement

- Put entry glue only in `src/app`.
- Keep route redirects and path normalization in top-level routing, not inside page components.
- Put reusable generic controls in `src/components`.
- Put domain logic, domain pages, and domain-specific panels inside `src/features/<domain>`.
- Keep editor shell, navigation tree, workspace tabs, and chrome helpers inside `src/features/workspace`.
- Keep workspace-local persistence helpers such as tree metadata, tabs, and sidebar width inside `src/features/workspace/lib`.
- Keep workspace tree shaping, flattening, folder-path derivation, and tree-order helpers inside `src/features/workspace/lib`.
- Keep workspace tree state hooks and workspace tree action hooks inside `src/features/workspace/hooks`.
- Keep workspace topbar and item-menu action hooks inside `src/features/workspace/hooks`.
- Keep workspace editor-pane prop builders and panel-assembly hooks inside `src/features/workspace/hooks`.
- Keep workspace screen-level composition inside `src/features/workspace/components`, not in `src/app`.
- Keep workspace tab state, activation flow, and tab persistence hooks inside `src/features/workspace`.
- Never build a Markdown editor in Kition: `.md` files open in the Note kit's own editor in `KitFrame` (`src/features/kits`), and the agent changes notes with `note_run`.
- Never build a table editor in Kition: table editing belongs to the Table kit. Kition's own code names no kit (`scripts/check-kit-neutral.mjs`); what it shows of a kit's file (its parts in the workspace tree) it reads through the kit's outline (`fetchKitOutline` in `src/api/kits.ts`).
- Keep Agent-specific config, timeline formatting, and chat UI inside `src/features/agent`.
- Keep Agent session state, streaming lifecycle, and model-selection hooks inside `src/features/agent`.
- Keep desktop settings subscription and synchronization hooks inside `src/features/settings/hooks`.
- Let `src/app/Shell.tsx` stay focused on route-level shell chrome, modal routing, and app-wide entry concerns.
- Let workspace screen components own editor-page composition, portal consumption, and feature orchestration.
- Do not place new Agent presentation logic back into `src/app/Shell.tsx`.
- Shared controls come from Kition Tessera (`@kition/tessera/ui`): buttons, form fields, Modal, Popover, Sheet, Switch, Confirm, Command. Add a missing generic control to Tessera, not to Kition; keep app-level business UI in `src/`.

## Kition Tessera

Kition Tessera is one npm package, `@kition/tessera` (components `@kition/tessera/ui`, icons
`@kition/tessera/icons`, tokens `@kition/tessera/tokens`), built from the public
`KitionAI/kition-tessera` repository and pinned to one exact version in `package.json`. Until its
first release under `@kition` it is installed from a rehearsal copy by alias
(`npm:@kitionstage/tessera@<version>`), so the code already imports the final name. Move it with
`node scripts/pin-tessera.mjs <version>` (or `npm:<scope>/tessera@<version>`);
`pnpm run check:tessera` fails when it is not one exact version. To try a Tessera change before
it is released, build it in a `kition-tessera` checkout beside this one and link its package:
`pnpm add @kition/tessera@link:../kition-tessera/packages` (do not commit the change).

- **Styles.** `src/app/styles.css` imports `@kition/tessera/ui/styles.css` into the `tessera` cascade
  layer, above Tailwind's reset (`reset` layer) and below everything unlayered, so a Tailwind class
  at a call site adjusts a Tessera control. The same file maps Tessera's theme tokens (`--kit-*`)
  to Kition's variables, light and dark. A feature's own component styles live in the feature and
  are imported by it, using those variables only: AI Chat's in `src/features/agent/agent.css`,
  `agentContent.css` and `agentComposer.css` (imported by its `public.ts`), its pane in the
  workspace in `src/features/workspace/components/WorkspaceAgentPane.css`.
- **Strings.** `src/app/TesseraStrings.tsx` gives Tessera's components their labels (Close,
  Confirm, Cancel, Show password, the sheet's name) from Kition's `common` namespace, in every
  locale.
- **Sizes.** Tessera's controls share one scale: `sm` 32px, `md` 36px, `lg` 40px; Kition's form
  fields use `lg`.

## Interface Text

- Every string a person reads or hears is in `src/i18n/locales/<locale>/*.json`, in all six
  locales, and is read with `t`. `scripts/check-i18n-raw-strings.mjs` (`pnpm run check:i18n`, also
  run by `pnpm lint`) fails on text written into `src/app` or `src/features`: between tags, in a
  visible attribute or member (`aria-label`, `title`, `placeholder`, `label`, `message`, any
  `*Label`, a system dialog's `purpose`, `shortcut`), in a toast, a confirmation or an error the
  workspace shows, in an amount's unit (`'0 KB'`), or as words a component returns.
  `tooling/i18n-raw-strings.baseline.json` lists the exceptions it still allows; it may only shrink.
- A plain `.ts` module whose text a person reads (a dialog title, an error a toast shows) reads it
  with `i18next.t(key, { ns })`. Prompts for the model stay English.
- Numbers, sizes, dates and lengths of time go through `Intl` with the interface language; a shortcut is
  shown with `shortcutLabel` (`src/lib/shortcutLabel.ts`), as the person's platform writes it.
- The macOS menu bar: `src-tauri/src/menu.rs` builds it with English labels, and the renderer names
  every row in the interface language through `set_menu_labels`
  (`src/services/desktopClient/nativeMenu.ts`), once the language is loaded and each time it
  changes. A new row gets its id in both files and a label in all six locales. Undo, Redo and
  Select All are not macOS's own rows, which would act on a kit's hidden text field: the page
  presses their keys in the kit that has the keyboard (`src/lib/editMenu.ts`).

## Size And Split Rules

- `src/app/App.tsx` must stay thin. It should only hold app bootstrap concerns.
- When a file grows beyond roughly 800 lines, split it before adding more behavior.
- If a component owns multiple panels, extract the panels into sibling files.
- If two files repeat model-building, formatting, or mapping logic, move it into `lib/` inside the feature or `src/lib/` if it is cross-feature.

Transition note:

- `src/app/Shell.tsx` remains a transition file. Do not keep expanding it inline. New behavior should be added through extracted subcomponents or feature utilities.
- `Shell.tsx` should trend toward orchestration only: routing, workspace state, persistence, and cross-feature coordination.
- Prefer a dedicated workspace screen/container under `src/features/workspace/components` instead of rebuilding editor-page assembly inside `src/app/Shell.tsx`.
- Keep `WorkspaceScreen.tsx` focused on state orchestration. Sidebar assembly and editor assembly should be split into sibling workspace screen components when the screen grows.
- Workspace tree, gallery, tab strip, topbar, and sidebar should continue living under `src/features/workspace`.
- Agent is a primary product capability. Prefer moving Agent work into `src/features/agent` even when the shell currently owns the surrounding workspace state.
- Prefer feature hooks or feature libs over new inline helper clusters inside `Shell.tsx`.
- Prefer a workspace hook for tab state instead of re-implementing tab open/close/activate logic inside `Shell.tsx`.
- Prefer workspace hooks for tree loading, create/delete/move flows, and root switching instead of rebuilding worktree behavior inline in `Shell.tsx`.
- Keep `useWorkspaceTreeActions.ts` as a thin composition hook.
- Put workspace document-list hydration, root switching, and local-folder reveal actions inside `src/features/workspace/hooks/useWorkspaceTreeLoader.ts`.
- Put workspace create-document, create-folder, and create-inside flows inside `src/features/workspace/hooks/useWorkspaceTreeCreateActions.ts`.
- Put workspace delete/move/reorder node flows inside `src/features/workspace/hooks/useWorkspaceTreeNodeActions.ts`.
- Prefer workspace hooks for topbar actions such as import/export entrypoints and item-menu commands instead of rebuilding them inline in `Shell.tsx`.

## Cleanup Rules

- Remove dead pages, dead wrapper files, and duplicated utilities when found.
- Avoid one-line indirection files unless they provide a stable public boundary with real value.
- Reuse `cn` from `@/lib/cn` instead of duplicating it.

## Implementation Workflow

When changing UI code:

1. Identify the owning domain first: `app`, `workspace`, `document`, `kits`, `settings`, or shared.
2. If the change is AI-chat or agent-run related, default ownership is `agent`.
3. Place new code in the smallest responsible scope.
4. Keep feature-local helpers near the feature.
5. Delete stale code that becomes unused after the refactor.
6. Run `npm run build:check` before finishing.

## Review Checklist

- Does the file live in the correct domain directory?
- Is the naming aligned with `Workspace*`, `Agent*`, and `Kit*`?
- Did the change avoid growing shell files unnecessarily?
- Was dead code removed if the refactor made it obsolete?
- Did `npm run build:check` pass?
