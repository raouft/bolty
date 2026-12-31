# Extension Guidance for Codex

This workspace inherits the root guidance in [AGENTS.md](../../AGENTS.md).

## Overview

This is the Bolty Chrome MV3 extension built with WXT + Svelte 5 + Tailwind/shadcn-svelte.

Use `bun`, not `npm`, `pnpm`, or `yarn`.

## What Lives Here

- background service worker orchestration
- offscreen document + SQLite WASM worker bootstrapping
- popup and sidepanel entrypoints; the full app is `apps/web` (app.boltymail.com), which the background worker serves over an external port (`connectWebApp`)
- extension UI shell and local-first mail experience
- runtime messaging: UI pages call the engine in the offscreen document through `src/lib/ui-platform.ts` (JSON-safe wire format in `@bolty/bridge`); the service worker starts the offscreen document, runs OAuth tabs, shows notifications and relays the web app's calls

## How To Run Or Check

From this workspace or the repo root:

- Dev server: `bun run dev`
- Build: `bun run build`
- Check: `bun run check`
- Typecheck: `bun run typecheck`

`bun run dev` writes `.output/chrome-mv3-dev` (load this unpacked for hot reload); `bun run build` writes `.output/chrome-mv3`.

`bun run dev` also watches `native/crates` and rebuilds the wasm core on Rust changes (`scripts/dev-core.ts`, ~15s). The offscreen document is bundled rather than served (Dia crashes otherwise), so a new core or an edit under `src/entrypoints/offscreen` restarts the dev server (`wxt.config.ts` hooks), which rebuilds it and reloads open pages. UI pages hot reload.

## Local Constraints

- Respect MV3 limitations and extension CSP constraints.
- UI surfaces should not talk directly to Gmail or SQLite; call the engine through `callCore` in `src/lib/ui-platform.ts`.
- Keep the main UX minimal and local-first.
- Prefer shared package APIs over duplicating logic in the extension.

## How This Fits The Larger Architecture

This is the main product surface. It consumes `@bolty/core-wasm` and `@bolty/ui`, with the Rust core running in the offscreen worker. The core owns sync, storage, Gmail access and Google sign-in (the service worker only hosts the sign-in tab). The only server is the content-free push relay (`bolty-relay`): it stores a keyed hash of the email and device push endpoints and sends empty pings that wake the service worker to refresh; it never sees tokens or mail.
