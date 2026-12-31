import init, { Core, type CoreEvent, recipientParts, renderEmail, renderSnippet, setLogSink, splitRecipients } from '@bolty/core-wasm';
import wasmUrl from '@bolty/core-wasm/bolty_wasm_bg.wasm?url';

import { toError, wireError } from '@bolty/bridge';

import { startDevLog } from '$lib/dev-log';

export type WorkerRequest =
  | { type: 'open'; redirectUri: string }
  | { type: 'call'; id: number; method: string; args: unknown[] }
  | { type: 'authorized'; id: number; url?: string; error?: { name: string; message: string } };

export type WorkerMessage =
  | { type: 'result'; id: number; ok: true; value: unknown }
  | { type: 'result'; id: number; ok: false; error: { name: string; message: string } }
  | { type: 'event'; event: CoreEvent }
  | { type: 'authorize'; id: number; url: string; interactive: boolean }
  | { type: 'fatal'; error: { name: string; message: string } };

const post = (message: WorkerMessage) => postMessage(message);
const devLog = startDevLog('engine');

let resolveCore!: (core: Core) => void;
let rejectCore!: (error: unknown) => void;
const ready = new Promise<Core>((resolve, reject) => {
  resolveCore = resolve;
  rejectCore = reject;
});
let redirectUri = '';
let nextAuthorizeId = 0;
const authorizing = new Map<number, { resolve: (url: string) => void; reject: (error: Error) => void }>();

async function open() {
  await init({ module_or_path: wasmUrl });
  if (import.meta.env.WXT_DEV_LOG_URL) setLogSink(devLog);
  const core = await Core.open(
    {
      relay_url: import.meta.env.WXT_RELAY_URL || undefined,
      google_client_id: import.meta.env.WXT_GOOGLE_CLIENT_ID,
      redirect_uri: redirectUri,
      backfill_target: 2000,
    },
    (event) => post({ type: 'event', event }),
    authorize,
  );
  resolveCore(core);
  addEventListener('online', () => core.refresh());
  await core.start();
}

// `chrome.identity` lives in the service worker, so the OAuth flow round-trips through it.
function authorize(url: string, interactive: boolean) {
  const id = nextAuthorizeId++;
  return new Promise<string>((resolve, reject) => {
    authorizing.set(id, { resolve, reject });
    post({ type: 'authorize', id, url, interactive });
  });
}

// Pure engine functions that are not `Core` methods.
const pureFunctions: Record<string, (...args: never[]) => unknown> = { recipientParts, renderEmail, renderSnippet, splitRecipients };

async function call(core: Core, method: string, args: unknown[]) {
  const pure = pureFunctions[method];
  if (pure) return (pure as (...args: unknown[]) => unknown)(...args);
  const fn = (core as unknown as Record<string, (...args: unknown[]) => unknown>)[method];
  if (typeof fn !== 'function' || method === 'free') {
    throw Object.assign(new Error(`Unknown core method ${method}`), { name: 'Invalid' });
  }
  return fn.apply(core, args);
}

onmessage = async ({ data }: MessageEvent<WorkerRequest>) => {
  switch (data.type) {
    case 'open':
      redirectUri = data.redirectUri;
      open().catch((error) => {
        console.error('[bolty] engine failed to start', error);
        rejectCore(error);
        post({ type: 'fatal', error: wireError(error) });
      });
      return;
    case 'authorized': {
      const pending = authorizing.get(data.id);
      authorizing.delete(data.id);
      if (data.url) pending?.resolve(data.url);
      else pending?.reject(toError(data.error ?? { name: 'Cancelled', message: 'Sign-in cancelled' }));
      return;
    }
    case 'call':
      try {
        const value = await call(await ready, data.method, data.args);
        post({ type: 'result', id: data.id, ok: true, value });
      } catch (error) {
        post({ type: 'result', id: data.id, ok: false, error: wireError(error) });
      }
  }
};
