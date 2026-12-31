import { defineConfig } from '@playwright/test';

export default defineConfig({
	testDir: '.',
	timeout: 60_000,
	use: { baseURL: 'http://localhost:4319', browserName: 'chromium' },
	webServer: { command: 'bun serve.ts', url: 'http://localhost:4319/smoke/index.html' }
});
