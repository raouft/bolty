import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  timeout: 30_000,
  fullyParallel: true,
  workers: 4,
  use: { baseURL: 'http://localhost:4321', browserName: 'chromium' },
  webServer: { command: 'bunx vite --config vite.config.ts', url: 'http://localhost:4321/' },
});
