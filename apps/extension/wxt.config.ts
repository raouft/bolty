import { createHash } from 'node:crypto';
import { type FSWatcher, appendFileSync, mkdirSync, readFileSync, watch, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, resolve } from 'node:path';

import tailwindcss from '@tailwindcss/vite';
import { type Plugin, loadEnv } from 'vite';
import { defineConfig } from 'wxt';

import { checkBackground } from './check-background';

const appRoot = process.cwd();
const workspaceRoot = resolve(appRoot, '../..');
const ENV_KEYS = ['WXT_RELAY_URL', 'WXT_GOOGLE_CLIENT_ID', 'WXT_EXTENSION_KEY', 'WXT_WEB_APP_URL'] as const;
// apps/web: its dev server in development, app.boltymail.com otherwise.
const WEB_APP_URL = { development: 'http://localhost:3002/', production: 'https://app.boltymail.com/' };

// Process env wins, then this app's .env files, then the repo root's.
function extensionEnv(mode: string) {
  const env: Record<string, string> = {
    WXT_WEB_APP_URL: mode === 'development' ? WEB_APP_URL.development : WEB_APP_URL.production,
    ...loadEnv(mode, workspaceRoot, 'WXT_'),
    ...loadEnv(mode, appRoot, 'WXT_'),
  };
  return Object.fromEntries(ENV_KEYS.map((key) => [key, env[key] ?? ''])) as Record<(typeof ENV_KEYS)[number], string>;
}

const coreDir = resolve(workspaceRoot, 'packages/core-wasm/pkg');
const offscreenDir = resolve(appRoot, 'src/entrypoints/offscreen');

// wasm-bindgen rewrites the package even when a build changed nothing.
function coreHash() {
  const hash = createHash('sha1');
  for (const file of ['bolty_wasm.js', 'bolty_wasm_bg.wasm']) {
    try {
      hash.update(readFileSync(resolve(coreDir, file)));
    } catch {
      // Mid-write; the next event hashes the finished file.
    }
  }
  return hash.digest('hex');
}

let devWatchers: FSWatcher[] = [];

// Dev builds post their logs here (src/lib/dev-log.ts) so they can be read without opening DevTools.
const DEV_PORT = 3001; // `wxt --port` in package.json
const DEV_LOG_PATH = '/__bolty/log';
const DEV_LOG_FILE = resolve(homedir(), '.local/state/bolty/extension-dev.log');

function devLog(): Plugin {
  return {
    name: 'bolty-dev-log',
    apply: 'serve',
    configureServer(server) {
      mkdirSync(dirname(DEV_LOG_FILE), { recursive: true });
      writeFileSync(DEV_LOG_FILE, '');
      server.middlewares.use(DEV_LOG_PATH, (req, res) => {
        let body = '';
        req.setEncoding('utf8');
        req.on('data', (chunk: string) => (body += chunk));
        req.on('end', () => {
          if (body) appendFileSync(DEV_LOG_FILE, `${body}\n`);
          res.setHeader('Access-Control-Allow-Origin', '*');
          res.end();
        });
      });
      console.log(`[bolty] extension logs → ${DEV_LOG_FILE}`);
    },
  };
}

export default defineConfig({
  hooks: {
    'build:done': (wxt) => {
      if (wxt.config.mode === 'production') checkBackground(resolve(wxt.config.outDir, 'background.js'));
    },
    // The offscreen engine is bundled once at startup (offscreen/index.html), so a new core
    // (scripts/dev-core.ts) or an offscreen edit needs a rebuild; Vite then reloads open pages.
    'server:started': (_wxt, server) => {
      let core = coreHash();
      let timer: ReturnType<typeof setTimeout> | undefined;
      const rebuild = (reason: 'core' | 'offscreen') => {
        clearTimeout(timer);
        timer = setTimeout(() => {
          if (reason === 'core') {
            const next = coreHash();
            if (next === core) return;
            core = next;
          }
          console.log(`[bolty] ${reason} changed, rebuilding the engine`);
          void server.restart();
        }, 800);
      };
      devWatchers = [
        watch(coreDir, () => rebuild('core')),
        watch(offscreenDir, { recursive: true }, () => rebuild('offscreen')),
      ];
    },
    'server:closed': () => {
      for (const watcher of devWatchers) watcher.close();
      devWatchers = [];
    },
  },
  srcDir: 'src',
  modules: ['@wxt-dev/module-svelte'],
  webExt: {
    disabled: true,
  },
  vite: ({ mode }) => ({
    define: Object.fromEntries(
      Object.entries({
        ...extensionEnv(mode),
        WXT_DEV_LOG_URL: mode === 'development' ? `http://localhost:${DEV_PORT}${DEV_LOG_PATH}` : '',
      }).map(([key, value]) => [`import.meta.env.${key}`, JSON.stringify(value)]),
    ),
    plugins: [tailwindcss(), devLog()],
    assetsInclude: ['**/*.wasm'],
    worker: { format: 'es' as const },
    resolve: {
      alias: {
        $lib: resolve(appRoot, 'src/lib'),
      },
    },
  }),
  manifest: ({ mode }) => {
    const { WXT_RELAY_URL, WXT_EXTENSION_KEY, WXT_WEB_APP_URL } = extensionEnv(mode);
    const relayOrigin = WXT_RELAY_URL ? new URL(WXT_RELAY_URL) : null;
    const webApp = new URL(WXT_WEB_APP_URL);
    // Plain-http origins (local dev servers) aren't covered by https://*/*.
    const httpOrigins = [relayOrigin, webApp].filter((url) => url && url.protocol !== 'https:').map((url) => `${url!.origin}/*`);
    return {
      name: 'Bolty',
      description: 'Local-first Gmail client for Chrome.',
      ...(WXT_EXTENSION_KEY ? { key: WXT_EXTENSION_KEY } : {}),
      content_security_policy: {
        extension_pages: "script-src 'self' 'wasm-unsafe-eval'; object-src 'self';",
      },
      permissions: ['identity', 'storage', 'alarms', 'offscreen', 'sidePanel', 'notifications', 'unlimitedStorage'],
      // Gmail, DoH and BIMI logos, which live on arbitrary sender domains.
      host_permissions: ['https://*/*', ...httpOrigins],
      // Only the web app may call the engine from a page; dev builds also serve the deployed one.
      externally_connectable: {
        matches: [...new Set([webApp.origin, new URL(WEB_APP_URL.production).origin])].map((origin) => `${origin}/*`),
      },
      side_panel: {
        default_path: 'sidepanel.html',
      },
      action: {
        default_title: 'Bolty',
      },
    };
  },
});
