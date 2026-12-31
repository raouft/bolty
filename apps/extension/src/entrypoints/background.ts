import type { AccountSummary, CoreEvent, Settings, ThreadPage, ThreadQuery } from '@bolty/core-wasm';

import {
  decode,
  encode,
  WEB_PORT,
  WEB_PROTOCOL,
  type WebMessage,
  type WebRequest,
  wireError,
  type WireResult,
} from '@bolty/bridge';
import { parseSettings } from '@bolty/ui/settings';

import {
  BACKGROUND_TARGET,
  type BackgroundRequest,
  CORE_EVENT,
  KEEPALIVE_PORT,
  REOPEN_AFTER_UPDATE_KEY,
  UPDATE_READY,
  UPDATE_READY_KEY,
} from '../lib/core-wire';
import { callEngine as callEngineShared } from '../lib/engine-call';
import { ensureOffscreenDocument } from '../lib/offscreen';
import { openWorkspaceTab } from '../lib/workspace-tab';
import { startDevLog } from '../lib/dev-log';

// The DOM lib lacks service worker globals, and the WebWorker lib conflicts with it.
interface WakeEvent extends Event {
  waitUntil(promise: Promise<unknown>): void;
}
const worker = globalThis as unknown as {
  registration: ServiceWorkerRegistration;
  addEventListener(type: 'push' | 'pushsubscriptionchange', listener: (event: WakeEvent) => void): void;
};

const KEEPALIVE_ALARM = 'bolty-engine-keepalive';
// The popup lists the same threads, so the badge always matches it.
const UNREAD_INBOX: ThreadQuery = {
  account_ids: [],
  mailbox: 'inbox',
  filter: { unread: true, starred: undefined, has_attachments: undefined },
  query: undefined,
  limit: 100,
  cursor: undefined,
};
// design/tokens.json accent and warn, light theme.
const BADGE_COLOR = '#4a67c8';
const BADGE_WARN_COLOR = '#d9473b';

function notificationIconUrl() {
  return `data:image/svg+xml;base64,${btoa(
    `<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128"><rect width="128" height="128" rx="28" fill="#18181b"/><path d="M28 38h72v52H28z" fill="#fafafa"/><path d="M30 40l34 24 34-24" fill="none" stroke="#18181b" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  )}`;
}

const THREAD_NOTIFICATION = 'thread:';

// Read lazily and dropped on SettingsChanged, so a toggle applies to the next alert.
let notificationsEnabled: Promise<boolean> | null = null;

function notificationsOn() {
  notificationsEnabled ??= (callEngine('settings') as Promise<Settings>).then(
    (settings) => parseSettings(settings).notifications,
    () => {
      notificationsEnabled = null;
      return true;
    },
  );
  return notificationsEnabled;
}

// Thread notifications carry the workspace ThreadKey so a click opens that thread.
function notify(title: string, message: string, thread?: { account_id: string; thread_id: string }) {
  const options = { type: 'basic' as const, iconUrl: notificationIconUrl(), title, message };
  const created = thread
    ? chrome.notifications.create(`${THREAD_NOTIFICATION}${encodeURIComponent(`${thread.account_id}\u0000${thread.thread_id}`)}`, options)
    : chrome.notifications.create(options);
  created.catch(() => undefined);
}

async function renderBadge() {
  const [accounts, page] = (await Promise.all([callEngine('accounts'), callEngine('threads', UNREAD_INBOX)])) as [
    AccountSummary[],
    ThreadPage,
  ];
  const count = page.threads.length;
  const signInLost = accounts.some((account) => account.needs_sign_in);
  await chrome.action.setBadgeBackgroundColor({ color: signInLost ? BADGE_WARN_COLOR : BADGE_COLOR });
  await chrome.action.setBadgeTextColor({ color: '#ffffff' });
  await chrome.action.setBadgeText({ text: signInLost ? '!' : count > 99 ? '99+' : count ? String(count) : '' });
}

let badgeRun: Promise<void> | null = null;
let badgeStale = false;

// Sync emits bursts of change events; coalesce them into one recount at a time.
function updateBadge() {
  if (badgeRun) {
    badgeStale = true;
    return;
  }
  badgeRun = (async () => {
    do {
      badgeStale = false;
      await renderBadge();
    } while (badgeStale);
  })()
    .catch((error) => console.warn('[bolty] badge update failed', error))
    .finally(() => {
      badgeRun = null;
    });
}

const cancelled = () => Object.assign(new Error('Sign-in cancelled'), { name: 'Cancelled' });

let closeSignInTab: (() => void) | null = null;

// Interactive sign-in runs in a normal tab: browsers size launchWebAuthFlow popups arbitrarily (Dia's is tiny),
// and a full tab shows the address bar and lets password managers and passkeys work.
async function authorizeInTab(url: string) {
  closeSignInTab?.();
  const redirectUri = new URL(url).searchParams.get('redirect_uri');
  if (!redirectUri) throw new Error('Sign-in URL has no redirect_uri');
  const [opener] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  const tab = await chrome.tabs.create({ url, openerTabId: opener?.id, index: opener ? opener.index + 1 : undefined });

  return new Promise<string>((resolve, reject) => {
    const finish = () => {
      chrome.tabs.onUpdated.removeListener(onUpdated);
      chrome.tabs.onRemoved.removeListener(onRemoved);
      closeSignInTab = null;
    };
    const onUpdated = (tabId: number, change: chrome.tabs.OnUpdatedInfo) => {
      if (tabId !== tab.id || !change.url?.startsWith(redirectUri)) return;
      finish();
      resolve(change.url);
      void chrome.tabs.remove(tabId).catch(() => undefined);
      if (opener?.id) {
        void chrome.tabs.update(opener.id, { active: true }).catch(() => undefined);
        void chrome.windows.update(opener.windowId, { focused: true }).catch(() => undefined);
      }
    };
    const onRemoved = (tabId: number) => {
      if (tabId !== tab.id) return;
      finish();
      reject(cancelled());
    };
    closeSignInTab = () => {
      finish();
      reject(cancelled());
      if (tab.id) void chrome.tabs.remove(tab.id).catch(() => undefined);
    };
    chrome.tabs.onUpdated.addListener(onUpdated);
    chrome.tabs.onRemoved.addListener(onRemoved);
  });
}

// Resolves with the URL Google redirects to. Silent renewals must not show UI.
async function authorize(url: string, interactive: boolean) {
  if (interactive) return authorizeInTab(url);
  try {
    const redirected = await chrome.identity.launchWebAuthFlow({ url, interactive: false, timeoutMsForNonInteractive: 10_000 });
    if (!redirected) throw new Error('Sign-in returned no redirect');
    return redirected;
  } catch (error) {
    // Google wants the user back; anything else (offline, timeout) is transient.
    if (navigator.onLine && /interaction required/i.test(String((error as Error)?.message ?? error))) {
      throw Object.assign(new Error('Sign in to Google again.'), { name: 'SignInRequired', cause: error });
    }
    throw error;
  }
}

function handleRequest(request: BackgroundRequest): Promise<unknown> {
  switch (request.type) {
    case 'authorize':
      return authorize(request.url, request.interactive);
    case 'sign-in':
      // Answered at once: the popup that asked closes as soon as Google's tab opens.
      void callEngine('connectAccount', request.email).catch((error: Error) => {
        if (error.name !== 'Cancelled') notify('Gmail not connected', error.message);
      });
      return Promise.resolve();
    case 'ensure-engine':
      return ensureOffscreenDocument(request.restart);
  }
}

const callEngine = (method: string, ...args: unknown[]) => callEngineShared(method, args, ensureOffscreenDocument);

function urlBase64ToBytes(base64: string) {
  const padded = (base64 + '='.repeat((4 - (base64.length % 4)) % 4)).replace(/-/g, '+').replace(/_/g, '/');
  return Uint8Array.from(atob(padded), (char) => char.charCodeAt(0));
}

// Lets the relay wake the extension with an empty push while no Bolty page is open.
async function subscribeToPush() {
  const key = (await callEngine('vapidPublicKey')) as string | null;
  const existing = await worker.registration.pushManager.getSubscription();
  if (!key) {
    await existing?.unsubscribe();
    await callEngine('setPushEndpoint', null);
    return;
  }
  const applicationServerKey = urlBase64ToBytes(key);
  const current = existing?.options.applicationServerKey;
  const sameKey =
    current?.byteLength === applicationServerKey.length &&
    new Uint8Array(current).every((byte, i) => byte === applicationServerKey[i]);
  if (existing && !sameKey) await existing.unsubscribe();
  const subscription =
    existing && sameKey
      ? existing
      : await worker.registration.pushManager.subscribe({ userVisibleOnly: false, applicationServerKey });
  await callEngine('setPushEndpoint', subscription.endpoint);
}

// The web app's open tabs, each holding one port; the page reconnects whenever the worker restarts.
const webPorts = new Set<chrome.runtime.Port>();

function postToWebApp(message: WebMessage) {
  for (const port of webPorts) port.postMessage(message);
}

function runWebRequest({ op, method, args }: WebRequest): Promise<unknown> {
  const decoded = decode(args) as unknown[];
  switch (op) {
    case 'core':
      return callEngineShared(method ?? '', decoded, ensureOffscreenDocument);
    case 'restartEngine':
      return ensureOffscreenDocument(true);
    case 'applyUpdate':
      return chrome.storage.session.get(UPDATE_READY_KEY).then((stored) => {
        if (stored[UPDATE_READY_KEY]) chrome.runtime.reload();
      });
  }
}

// The manifest's externally_connectable list: dev builds also accept the deployed web app.
const webAppOrigins = new Set(chrome.runtime.getManifest().externally_connectable?.matches?.map((match) => new URL(match).origin));

function connectWebApp(port: chrome.runtime.Port) {
  if (port.name !== WEB_PORT || !webAppOrigins.has(port.sender?.origin ?? '')) {
    port.disconnect();
    return;
  }
  webPorts.add(port);
  port.onDisconnect.addListener(() => webPorts.delete(port));
  port.onMessage.addListener((request: WebRequest) => {
    runWebRequest(request).then(
      (value) => port.postMessage({ type: 'result', id: request.id, result: { ok: true, value: encode(value) } } satisfies WebMessage),
      (error: unknown) =>
        port.postMessage({ type: 'result', id: request.id, result: { ok: false, error: wireError(error) } } satisfies WebMessage),
    );
  });
  port.postMessage({ type: 'hello', protocol: WEB_PROTOCOL, version: chrome.runtime.getManifest().version } satisfies WebMessage);
}

function handleCoreEvent(event: CoreEvent) {
  postToWebApp({ type: 'event', event: encode(event) });
  switch (event.type) {
    case 'NewMail':
      void notificationsOn().then((on) => on && notify(event.from, event.subject || event.snippet, event));
      updateBadge();
      return;
    case 'ThreadsChanged':
    case 'AccountsChanged':
      updateBadge();
      return;
    case 'SnoozeWoke':
      void notificationsOn().then((on) => on && notify('Back in your inbox', event.subject, event));
      return;
    case 'SettingsChanged':
      notificationsEnabled = null;
      return;
    case 'SendFailed':
      notify('Message not sent', event.error);
      return;
    case 'AuthExpired':
      notify('Bolty', 'Gmail sign-in expired. Open Bolty to reconnect.');
      updateBadge();
  }
}

// Chrome holds an update while Bolty pages are open; apply it once none are, else ask them to restart.
async function applyUpdateWhenIdle() {
  const { [UPDATE_READY_KEY]: ready } = await chrome.storage.session.get(UPDATE_READY_KEY);
  if (!ready) return;
  const { TAB, POPUP, SIDE_PANEL } = chrome.runtime.ContextType;
  const open = await chrome.runtime.getContexts({ contextTypes: [TAB, POPUP, SIDE_PANEL] });
  if (open.length === 0) chrome.runtime.reload();
}

async function reopenAfterUpdate() {
  const { [REOPEN_AFTER_UPDATE_KEY]: reopen } = await chrome.storage.local.get(REOPEN_AFTER_UPDATE_KEY);
  if (!reopen) return;
  await chrome.storage.local.remove(REOPEN_AFTER_UPDATE_KEY);
  await openWorkspaceTab();
}

function startEngine() {
  ensureOffscreenDocument().catch((error) => console.error('[bolty] engine startup failed', error));
}

export default defineBackground(() => {
  startDevLog('background');
  startEngine();
  updateBadge();
  subscribeToPush().catch((error) => console.warn('[bolty] push subscription failed', error));
  worker.addEventListener('push', (event) => event.waitUntil(callEngine('refresh')));
  worker.addEventListener('pushsubscriptionchange', (event) => event.waitUntil(subscribeToPush()));
  void chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: false });
  void chrome.alarms.create(KEEPALIVE_ALARM, { periodInMinutes: 1 });

  chrome.runtime.onStartup.addListener(startEngine);
  chrome.runtime.onInstalled.addListener(({ reason }) => {
    if (reason === chrome.runtime.OnInstalledReason.UPDATE) void reopenAfterUpdate();
  });
  chrome.runtime.onUpdateAvailable.addListener(() => {
    void chrome.storage.session.set({ [UPDATE_READY_KEY]: true }).then(() => {
      chrome.runtime.sendMessage({ type: UPDATE_READY }).catch(() => undefined);
      postToWebApp({ type: 'update-ready' });
      return applyUpdateWhenIdle();
    });
  });
  chrome.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name !== KEEPALIVE_ALARM) return;
    startEngine();
    void applyUpdateWhenIdle();
  });
  chrome.notifications.onClicked.addListener((id) => {
    void openWorkspaceTab(id.startsWith(THREAD_NOTIFICATION) ? { thread: decodeURIComponent(id.slice(THREAD_NOTIFICATION.length)) } : {});
    chrome.notifications.clear(id).catch(() => undefined);
  });

  // The offscreen document pings this port during interactive sign-in so the idle timer can't end the worker mid-flow.
  chrome.runtime.onConnect.addListener((port) => {
    if (port.name === KEEPALIVE_PORT) port.onMessage.addListener(() => undefined);
  });
  chrome.runtime.onConnectExternal.addListener(connectWebApp);

  chrome.runtime.onMessage.addListener((message: BackgroundRequest | { type: string; event: CoreEvent }, _sender, sendResponse) => {
    if ('event' in message && message.type === CORE_EVENT) {
      handleCoreEvent(message.event);
      return false;
    }
    if (!('target' in message) || message.target !== BACKGROUND_TARGET) {
      return false;
    }
    handleRequest(message).then(
      (value) => sendResponse({ ok: true, value } satisfies WireResult),
      (error: unknown) => sendResponse({ ok: false, error: wireError(error) } satisfies WireResult),
    );
    return true;
  });
});
