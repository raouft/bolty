import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

export default defineConfig({
  root: import.meta.dirname,
  plugins: [svelte({ configFile: false }), tailwindcss()],
  // Apart from the app's own cache, which a running dev server uses.
  cacheDir: join(tmpdir(), 'bolty-web-smoke-vite'),
  server: { port: 4321, strictPort: true, fs: { allow: [resolve(import.meta.dirname, '../../..')] } },
});
