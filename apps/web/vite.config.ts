import { resolve } from 'node:path';

import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte(), tailwindcss()],
  // Email frames load Calibre from /calibre/ (UiPlatform.fontBaseUrl).
  publicDir: resolve(import.meta.dirname, '../../packages/ui/src/assets/fonts'),
  build: { rollupOptions: { input: ['index.html', 'privacy.html'] } },
  server: { port: 3002, strictPort: true },
  preview: { port: 3002, strictPort: true },
});
