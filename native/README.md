# Bolty native

Native Bolty apps over one shared Rust core.

## Layout

- `crates/bolty-model`: sans-IO domain logic (models, search grammar, Gmail normalization, MIME, sync policy). Builds for `wasm32-unknown-unknown`; the extension runs it as `bolty-wasm`.
- `crates/bolty-gmail`: Gmail REST client (batch fetch, per-user rate limiter, retries, 401 refresh).
- `crates/bolty-auth`: Google sign-in done by the client: PKCE on a loopback redirect (desktop), implicit grant via the host (browser).
- `crates/bolty-relay-client`: relay device registration and the `/events` ping stream.
- `crates/bolty-relay`: the push relay server (axum + SQLite). See `docs/relay.md`.
- `crates/bolty-core`: store (rusqlite, bundled SQLite + FTS5) and engine (Gmail history sync, watch renewal, optimistic actions + retry queue, compose/undo send, snooze timers). Secrets come from the host via `SecretStore`.
- `crates/bolty-ffi`: UniFFI surface. Swift for macOS.
- `apps/macos`: SwiftUI app (macOS 26+). `project.yml` is the XcodeGen spec; `BoltyCore/` is a local Swift package wrapping the generated bindings + xcframework.

## Commands

- `scripts/dev-macos.sh`: build core, generate bindings, build and launch the app
- `scripts/build-macos-core.sh [debug|release]`: core + bindings only
- `scripts/check-wasm.sh`: verify `bolty-core` still builds for WASM
- `scripts/dev-relay.sh`: run the relay locally with the `BOLTY_RELAY_*` values from the monorepo `.env`
- `cargo test`: core tests
- `scripts/clean.sh` (`bun run clean:native` from the repo root): delete Rust and Xcode build output. Cargo never fully prunes `target/`, so run it when the folder gets large

Requires Rust stable, Xcode 26+, and `brew install xcodegen`. `BOLTY_RELAY_URL`, `BOLTY_GOOGLE_DESKTOP_CLIENT_ID` and `BOLTY_GOOGLE_DESKTOP_CLIENT_SECRET` are read from the monorepo `.env`. Debug builds keep secrets in a file in the app container; release builds use the Keychain.
