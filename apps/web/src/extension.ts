// The page's link to the Bolty extension, which runs the engine and holds all mail and tokens.
// One external port carries every call; it drops whenever Chrome stops the extension's worker
// and is reopened at once.
import type { CoreEvent } from '@bolty/core-wasm';
import {
  decode,
  encode,
  EXTENSION_ID,
  toError,
  WEB_PORT,
  WEB_PROTOCOL,
  type WebMessage,
  type WebOp,
  type WireResult,
} from '@bolty/bridge';
import { appTabHash, type UiPlatform } from '@bolty/ui';

export const STORE_URL = `https://chromewebstore.google.com/detail/${EXTENSION_ID}`;

export type ExtensionStatus =
  | { state: 'ready' }
  | { state: 'missing' }
  /** The extension speaks an older protocol than this page. */
  | { state: 'outdated' }
  /** The extension is ahead of this page, which a reload fixes. */
  | { state: 'newer' };

// The worker answers on connect; a cold start takes well under this.
const HELLO_TIMEOUT_MS = 5_000;
// Right after an update the extension is briefly gone while Chrome reloads it.
const PROBE_ATTEMPTS = 3;

let port: chrome.runtime.Port | null = null;
let opening: Promise<chrome.runtime.Port> | null = null;
let nextId = 0;
const pending = new Map<number, (result: WireResult) => void>();
const eventListeners = new Set<(event: CoreEvent) => void>();
const updateListeners = new Set<() => void>();
const lostListeners = new Set<(status: ExtensionStatus) => void>();

class LinkError extends Error {
  constructor(readonly status: ExtensionStatus) {
    super(`Bolty extension ${status.state}`);
  }
}

function open(): Promise<chrome.runtime.Port> {
  return new Promise((resolve, reject) => {
    // chrome.runtime only exists on pages an installed extension lists in externally_connectable.
    if (!globalThis.chrome?.runtime?.connect) {
      reject(new LinkError({ state: 'missing' }));
      return;
    }
    const next = chrome.runtime.connect(EXTENSION_ID, { name: WEB_PORT });
    const timer = setTimeout(() => {
      next.disconnect();
      reject(new LinkError({ state: 'missing' }));
    }, HELLO_TIMEOUT_MS);
    next.onMessage.addListener((message: WebMessage) => {
      if (message.type === 'hello') {
        clearTimeout(timer);
        if (message.protocol === WEB_PROTOCOL) {
          resolve(next);
        } else {
          next.disconnect();
          reject(new LinkError({ state: message.protocol < WEB_PROTOCOL ? 'outdated' : 'newer' }));
        }
        return;
      }
      receive(message);
    });
    next.onDisconnect.addListener(() => {
      clearTimeout(timer);
      // Reading lastError keeps Chrome from logging it as unchecked.
      void chrome.runtime.lastError;
      reject(new LinkError({ state: 'missing' }));
      if (port === next) dropped();
    });
  });
}

function receive(message: WebMessage) {
  switch (message.type) {
    case 'result':
      pending.get(message.id)?.(message.result);
      pending.delete(message.id);
      return;
    case 'event':
      for (const listener of eventListeners) listener(decode(message.event) as CoreEvent);
      return;
    case 'update-ready':
      for (const listener of updateListeners) listener();
  }
}

function dropped() {
  port = null;
  for (const settle of pending.values()) {
    // Not EngineDown: the port reconnects below, and a failed reconnect reports through onLost.
    settle({ ok: false, error: { name: 'Disconnected', message: 'Lost the connection to the Bolty extension' } });
  }
  pending.clear();
  // Reconnect now, so engine events keep arriving while the page is idle.
  void probe().then((status) => {
    if (status.state === 'ready') return;
    for (const listener of lostListeners) listener(status);
  });
}

function connected(): Promise<chrome.runtime.Port> {
  if (port) return Promise.resolve(port);
  opening ??= open()
    .then((next) => (port = next))
    .finally(() => {
      opening = null;
    });
  return opening;
}

/** Connects, giving an extension that is mid-update a few seconds to come back. */
export async function probe(): Promise<ExtensionStatus> {
  for (let attempt = 1; ; attempt++) {
    try {
      await connected();
      return { state: 'ready' };
    } catch (error) {
      const status = error instanceof LinkError ? error.status : ({ state: 'missing' } as const);
      if (status.state !== 'missing' || attempt === PROBE_ATTEMPTS || !globalThis.chrome?.runtime?.connect) return status;
      await new Promise((resolve) => setTimeout(resolve, 1_000));
    }
  }
}

/** Settles once an extension that went away answers again. */
export async function returned(): Promise<void> {
  while ((await probe()).state !== 'ready') await new Promise((resolve) => setTimeout(resolve, 3_000));
}

/** Fires when the extension goes away (removed, disabled) or comes back with another protocol. */
export function onLost(listener: (status: ExtensionStatus) => void) {
  lostListeners.add(listener);
  return () => lostListeners.delete(listener);
}

async function request(op: WebOp, args: unknown[], method?: string): Promise<unknown> {
  const link = await connected();
  const id = ++nextId;
  const result = await new Promise<WireResult>((resolve) => {
    pending.set(id, resolve);
    link.postMessage({ id, op, method, args: encode(args) });
  });
  if (!result.ok) throw toError(result.error);
  return decode(result.value);
}

export const webUiPlatform: UiPlatform = {
  callCore: (method, args) => request('core', args, method),

  onCoreEvent(listener) {
    eventListeners.add(listener);
    return () => eventListeners.delete(listener);
  },

  // This page is the app tab.
  async openAppTab(options = {}) {
    if (options.auth) location.assign('/?auth=1');
    else {
      const hash = appTabHash(options);
      if (hash) location.hash = hash;
    }
  },

  fontBaseUrl: `${location.origin}/calibre/`,
  isDev: import.meta.env.DEV,

  async restartEngine() {
    await request('restartEngine', []).catch(() => undefined);
    location.reload();
  },

  onUpdateReady(listener) {
    updateListeners.add(listener);
    return () => updateListeners.delete(listener);
  },

  // The extension reloads itself if an update is waiting; the reloaded page reconnects to it.
  applyUpdate() {
    void request('applyUpdate', [])
      .catch(() => undefined)
      .finally(() => location.reload());
  },
};
