# Repository Guidance for Codex

## Overview

This repository is a Bun + Turborepo monorepo for Bolty, a local-first Gmail client. It ships a native macOS app and a Chrome MV3 extension, both running one Rust core (`native/crates`), plus a small push relay (`bolty-relay`). The extension's full-tab app is served as a web app at app.boltymail.com (`apps/web`), which runs no engine of its own: it calls the extension's.

If `AGENTS.local.md` exists, read it too: it holds the maintainer's own instructions and is not committed.

@AGENTS.local.md

Use `bun`, not `npm`, `pnpm`, or `yarn`.

Prefer small, targeted changes over broad refactors. Follow existing patterns before introducing new ones.

## Repo Layout

- `native/crates`: Rust core (engine, store, Gmail, Google auth, relay client); `bolty-ffi` for Swift, `bolty-wasm` for the browser; `bolty-relay` is the push relay server; `bolty-mcp` is the MCP server inside the macOS app (`native/docs/mcp.md`)
- `native/apps/macos`: SwiftUI macOS app
- `apps/landing`: Astro marketing site (`bun run build` in the workspace; not part of the product UI)
- `apps/extension`: Chrome MV3 extension built with WXT + Svelte 5, hosting `bolty-wasm` in an offscreen worker; popup and side panel
- `apps/web`: the full app at app.boltymail.com (Vite + Svelte); mounts `BoltyApp` and reaches the extension's engine over an `externally_connectable` port
- `packages/bridge`: the JSON wire format and the web app ↔ extension protocol (`WEB_PROTOCOL`; bump it when a message changes shape, together with `WEB_PROTOCOL_SINCE` and the extension version. Production web deploys fail until the Chrome Web Store serves that version)
- `packages/core-wasm`: wasm-bindgen output of `bolty-wasm` with generated TS types
- `design/tokens.json`: colour tokens for both UIs
- `packages/config`: shared TS and test config
- `packages/ui`: the extension's Svelte UI

Dependency flow should stay directional:
- apps depend on packages
- feature logic should live in packages when reusable
- keep package boundaries clean instead of moving app-specific hacks into shared code

## How To Run Things

From the repository root:

- Install: `bun install`
- Dev: `bun run dev`
- Build: `bun run build`
- Check: `bun run check`
- Test: `bun run test`
- Typecheck: `bun run typecheck`

Read logs from files, not DevTools:

- Extension (dev builds under `bun run dev`): `~/.local/state/bolty/extension-dev.log`. Every context posts to it (engine worker with the core's tracing, offscreen, background, popup, sidepanel), including warnings, errors and uncaught failures. It resets when the dev server starts.
- macOS app: the core writes `~/Library/Containers/app.bolty.mac.dev/Data/Library/Application Support/Bolty/core.log` for dev builds and `app.bolty.mac` for the installed app (`BOLTY_LOG` sets the filter).

Use the smallest relevant command for the area you change. Do not default to unrelated full-repo work if a workspace-level check is sufficient.

## Coding Conventions

- Use strict TypeScript and avoid `any` unless there is no practical alternative.
- Prefer existing helpers, contracts, and shared package APIs over ad hoc inline logic.
- Keep UI changes aligned with the current minimal, local-first product direction.
- For extension/runtime work, be careful with MV3 constraints, offscreen worker boundaries, and cross-context messaging.
- For relay work, assume secrets come from env vars only.

## UI Parity (macOS and extension)

The macOS app (`native/apps/macos`) and the extension UI (`packages/ui`) are two renderings of one product. They must not drift.

- Every user-visible UI change lands in both in the same change: layout, copy, hover/cursor states, shortcuts, commands, dialogs, empty and loading states. If one side cannot have it (platform-only surface such as the sidepanel or native window chrome), say so in the summary.
- Views, folders, key bindings, help and command palette entries live once in `native/crates/bolty-model/src/ui.rs` (`ui_spec()`). Both UIs render them and map each `Command` to an action (`App/Commands.swift`, `packages/ui/src/workspace/shortcuts.ts`). Add or change a shortcut or palette entry there, then rebuild the bindings (`native/scripts/build-macos-core.sh`, `native/scripts/build-wasm.sh`).
- Behaviour and data belong in the Rust core, not in either UI. Before adding logic to Swift or TypeScript, check whether it should live in `native/crates` and be called from both.
- Colours come from `design/tokens.json`. Edit it and run `bun run tokens`; never edit `packages/ui/src/tokens.css` or `Support/Palette.swift` directly. `bun run test` fails when they are stale.
- Every clickable element shows the pointer cursor (`.clickable`/`.pressable` button styles in Swift; a base rule in `packages/ui/src/app.css` covers buttons, links and ARIA roles, so custom clickable `div`s need `role="button"`).
- `design/parity.json` pairs each extension UI file with its macOS counterpart. `bun run check:parity` fails when a change touches one side of a pair but not the other; CI runs it on every commit, and a Claude Code Stop hook runs it before a session ends. A one-sided change on purpose ends its commit subject with `(extension only)` or `(macOS only)`. New UI files go into the manifest (a pair, or `extensionOnly`/`macosOnly` with the reason); `bun run test` fails otherwise.
- Shared interaction patterns have one component per platform: top-bar menus use `Dropdown.svelte` / `Dropdown.swift`. Build new menus on them instead of hand-rolling dismiss logic.
- Verify both: `bun run check` in `packages/ui` and `native/scripts/dev-macos.sh`.

### Behaviour checklist

Matching code is not matching behaviour; SwiftUI and the DOM differ in layering, hit-testing, focus and animation. When porting, fixing or reviewing UI, check each that applies on both platforms:

- **Dismissal:** what closes it (outside click anywhere in the window including the top bar, Esc, re-clicking the trigger, opening another menu) and whether the dismissing click is swallowed.
- **Pointer:** hover states, cursor, click vs ⌘/⇧-click, window dragging.
- **Keyboard and focus:** shortcuts, where focus goes on open and close, typing in fields not triggering shortcuts.
- **Motion:** what animates, and what stays instant (reloads, view switches); reduced motion.
- **States:** loading, empty, error, offline, signed out.
- **Data timing:** optimistic updates, undo, and reloads after a store change.

## Environment And Secrets

- Never commit secrets, tokens, or credentials.
- Use repo-root `.env` / `.env.local`.
- Workspace apps may load env from the repo root; do not create extra env files unless the repo already expects them.

## Change Expectations

For non-trivial work:

- update tests if behavior changes
- run the smallest relevant checks for the touched workspace
- keep diffs scoped to the request
- update docs when behavior or workflow changes materially

## Local Constraints

- Use `bun`, not `npm`, `pnpm`, or `yarn`.
- Avoid introducing new production dependencies unless there is a clear need.
- Avoid changing CI, secrets handling, or infra config unless the task explicitly requires it.

## Architecture Notes

- Both apps keep email content local; the Rust core owns sync, storage and Gmail access.
- The relay never keeps Gmail tokens and never sees thread IDs or mail: it maps a keyed hash of the email to device push endpoints and sends content-free "check now" pings. With view tracking on it also counts loads of a hashed pixel token; only the client knows which mail the token belongs to. Clients own sign-in and the Gmail watch.
- Shared packages should stay platform-agnostic where possible.
