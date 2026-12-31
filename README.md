# Bolty

Bolty is a local-first Gmail client with a shared core that ships on multiple surfaces: a Chrome MV3 extension and a native macOS app (`native/`: Rust core + SwiftUI).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/mac-inbox-dark.webp">
  <img src="docs/mac-inbox-light.webp" alt="The Bolty macOS app showing a unified inbox for two accounts, with labels, attachments and unread mail. All mail shown is invented.">
</picture>

## Features

- Fast Gmail sync: OAuth, thread/label sync, history deltas, instant push through a content-free relay, offline mutation queue
- Threaded reading: conversation view with expand/collapse, sandboxed HTML rendering, attachment downloads
- Keyboard-first: command palette (⌘K), `j/k` navigation, `e` archive, `#` trash, `!` spam, `h` snooze, `m` mute, `r/a/f` reply/reply-all/forward, `g` + `i/s/t/d/h` mailbox jumps, ⌘Enter send
- Triage: archive, trash, spam, star, read/unread, labels, mute (future replies skip the inbox)
- Snooze & reminders: presets or custom time, plus "remind me if no reply" follow-ups that auto-cancel when a reply arrives
- Search: local FTS with `from:`, `to:`, `subject:`, `label:`, `before:`/`after:`, `is:unread/read/starred`, `has:attachment`
- Compose: rich text, attachments, per-account signatures on both apps, autosaved drafts, configurable undo send (5 to 30s), send later scheduling
- Split inbox: Important / Other tabs (Gmail IMPORTANT label) plus custom saved views from any search
- Snippets: reusable templates with `{{firstName}}`, `{{fullName}}`, `{{email}}`, `{{subject}}` variables
- Tracker blocking: leaves out the invisible images that report when you open a mail, and shows a shield naming who would have known (on by default)
- View tracking: see when mail you send is viewed (off by default, needs a relay)
- MCP server (macOS): AI apps on the same Mac can search and read mail, organize it, write drafts and, behind a separate switch, send them (off by default, see `native/docs/mcp.md`)
- Contact context: sender details and recent conversations inside the thread view
- Settings: one page (⌘,) for theme, sender avatars, notifications, autocomplete, undo send, signatures, snippets and accounts, stored in the core and shared by every surface
- Local-first storage: SQLite (WASM/OPFS) cache with FTS5, works offline, replays queued actions

## Workspace layout

- `apps/extension`: WXT + Svelte 5 browser extension (thin shell over the shared core)
- `apps/web`: the full app at app.boltymail.com, which calls the extension's engine
- `native/`: Rust core, macOS app and `bolty-relay`, the push relay (see `native/docs/relay.md`)
- `packages/core-wasm`: the Rust core built for the browser
- `packages/bridge`: the wire format between the web app and the extension
- `packages/ui`: shared Svelte UI components (the full workspace UI used by both surfaces)
- `apps/landing`: Astro marketing site
- `packages/config`: shared TypeScript and test config

Shared packages must stay surface-agnostic: no `chrome.*`/`browser.*` outside `apps/extension`, no `node:` imports in shared packages. This is enforced by `bun run check:divergence` (also part of `bun run test`).

## Getting started

1. `bun install`
2. Copy `.env.example` to `.env`
3. Fill the client envs (see `.env.example`):
   - `WXT_GOOGLE_CLIENT_ID`, `WXT_EXTENSION_KEY`, `WXT_RELAY_URL` for the extension
   - `BOLTY_GOOGLE_DESKTOP_CLIENT_ID`, `BOLTY_GOOGLE_DESKTOP_CLIENT_SECRET`, `BOLTY_RELAY_URL` for macOS
4. Build and load the extension once with `bun run build` so you can verify the extension ID in `chrome://extensions`

Without a relay URL the clients still work; they poll Gmail every few minutes instead of getting instant pushes.

## Daily workflow

- `bun run dev`: the extension dev server, against the deployed relay in `WXT_RELAY_URL`
- `native/scripts/dev-macos.sh`: build and run the macOS app
- `bun run dev:relay`: a local relay on `127.0.0.1:8790`, only when changing the relay itself
- `bun run check:divergence`: runs the surface-divergence grep gate on shared packages
- The extension dev server no longer auto-opens a managed browser. Load `apps/extension/.output/chrome-mv3-dev` unpacked in your normal browser profile once; it hot-reloads while `bun run dev` runs. `.output/chrome-mv3` is the `bun run build` output and never updates on its own
- The extension dev server is pinned to `http://localhost:3001` so the unpacked dev build does not drift between ports across restarts

## Releasing

- **macOS (this Mac only):** `bun run install:mac` builds a Release app from the committed tree, signs it with your Apple Development certificate (free with an Apple ID: Xcode > Settings > Accounts > Manage Certificates), so the Keychain keeps trusting new builds, replaces `/Applications/Bolty.app` and relaunches it. Pass `--dirty` to include uncommitted changes. Your mailbox, settings and sign-in carry over. Dev builds (`native/scripts/dev-macos.sh`) are a separate app, `Bolty Dev` (`app.bolty.mac.dev`), with their own data.
- **Extension:** `bun run release:extension [patch|minor|major|X.Y.Z]` bumps `apps/extension/package.json`, commits, tags `extension-vX.Y.Z` and pushes. `.github/workflows/release-extension.yml` tests, builds and submits it to the Chrome Web Store, and Chrome updates installed copies after review.
- **Web app:** Vercel deploys `main` on every push. A production build fails while the store serves an extension older than `WEB_PROTOCOL_SINCE`; `.github/workflows/deploy-web.yml` checks every two hours and redeploys through a Vercel deploy hook once the store catches up.

GitHub secrets: `CWS_CLIENT_ID`, `CWS_CLIENT_SECRET`, `CWS_REFRESH_TOKEN`, `CWS_PUBLISHER_ID`, `VERCEL_DEPLOY_HOOK_URL`. Variables: `WXT_GOOGLE_CLIENT_ID`, `WXT_RELAY_URL`.

## How sync works

Clients sign in to Google themselves and talk to Gmail directly; Gmail tokens and mail never leave the device. Each client renews a Gmail `watch` on the relay's Pub/Sub topic daily. When mail changes, Gmail notifies Pub/Sub, Pub/Sub pushes `{emailAddress, historyId}` to the relay, and the relay pings that account's devices with a content-free "check now" over SSE (or Web Push when the extension is asleep). The client then pulls `history.list` from Gmail. The relay stores a keyed hash of each email address, device push endpoints and, when view tracking is on, a hashed token and open times per tracked mail. Setup and self-hosting: `native/docs/relay.md`.

## Gmail OAuth notes

- The extension signs in with `chrome.identity.launchWebAuthFlow` (implicit grant, silent renewal) using a `Web application` OAuth client whose redirect URIs include `https://<extension-id>.chromiumapp.org/oauth2`. Pin the ID with `WXT_EXTENSION_KEY`.
- macOS signs in with a `Desktop app` OAuth client (PKCE on a `127.0.0.1` loopback redirect); the refresh token stays in the Keychain.
- Both clients must live in the same Google Cloud project as the relay's Pub/Sub topic, or `users.watch` is rejected.
- `bun run dev` and manually loaded unpacked builds can use different extension IDs if no manifest key is pinned.
- If you hit `Error 400: redirect_uri_mismatch`, verify the loaded extension ID in `chrome://extensions` and that its `chromiumapp.org` redirect is registered on the Web client.
- The extension build picks up `WXT_*` values from the repo-root `.env` or `apps/extension/.env`.
- `bun run zip` in `apps/extension` builds the Chrome Web Store upload (`.output/*-chrome.zip`) without the manifest `key`, which the store rejects; the store item's ID matches the pinned key.

## Licence

The code is under the [MIT licence](LICENSE). These parts are not:

- **Calibre** (`Calibre-*.otf`, `calibre-*.woff2`) is a commercial typeface, © Klim Type Foundry, all rights reserved. The MIT licence gives you no right to use or redistribute it. Get your own licence from [Klim](https://klim.co.nz) or swap in another font.
- **JetBrains Mono** is under the [SIL Open Font License](native/apps/macos/Bolty/Resources/Fonts/JetBrainsMono-OFL.txt).

## Current scope

Real Gmail OAuth on each client, local-first Gmail sync in the extension and macOS app, and instant push through a self-hostable relay. Billing remains deferred.
