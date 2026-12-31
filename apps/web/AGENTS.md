# Web App Guidance

The full Bolty app at app.boltymail.com. It is a static Vite + Svelte site that mounts `BoltyApp` from `@bolty/ui`. It has no engine, storage or tokens: every call goes to the installed extension over one `externally_connectable` port (`src/extension.ts`, protocol in `@bolty/bridge`).

- Dev: `bun run dev` from the repo root starts this on http://localhost:3002 next to the extension, whose dev manifest allows that origin.
- Build: `bun run build` writes `dist/` (static; deploy anywhere).
- Without the extension, or with a mismatched `WEB_PROTOCOL`, `Gate.svelte` shows instead of the app.
- Only this site's own scripts may run (CSP in `index.html`): the page can read all mail through the extension, so add no third-party scripts.
