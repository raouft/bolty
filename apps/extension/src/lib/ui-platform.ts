import type { CoreEvent } from '@bolty/core-wasm';
import type { UiPlatform } from '@bolty/ui';

import { BACKGROUND_TARGET, CORE_EVENT, REOPEN_AFTER_UPDATE_KEY, UPDATE_READY, UPDATE_READY_KEY } from '$lib/core-wire';
import { callEngine } from '$lib/engine-call';
import { openWorkspaceTab } from '$lib/workspace-tab';

const ensureEngine = (restart: boolean) => chrome.runtime.sendMessage({ target: BACKGROUND_TARGET, type: 'ensure-engine', restart });
const callCore = (method: string, args: unknown[]) => callEngine(method, args, ensureEngine);

// Reloading or updating the extension orphans its open pages: chrome.runtime loses its id.
const orphaned = () => !chrome.runtime?.id;
const ORPHAN_CHECK_MS = 10_000;

/** Chrome extension implementation of the shared UI's platform port. */
export const chromeUiPlatform: UiPlatform = {
  callCore,

  onCoreEvent(listener) {
    const handler = (message: { type?: string; event?: CoreEvent }) => {
      if (message?.type === CORE_EVENT && message.event) listener(message.event);
    };
    chrome.runtime.onMessage.addListener(handler);
    return () => chrome.runtime.onMessage.removeListener(handler);
  },

  openAppTab: openWorkspaceTab,

  openBackgroundTab: (url) => void chrome.tabs.create({ url, active: false }),

  signIn: (email) => chrome.runtime.sendMessage({ target: BACKGROUND_TARGET, type: 'sign-in', email }),

  async restartEngine() {
    if (!orphaned()) await ensureEngine(true).catch(() => undefined);
    location.reload();
  },

  onUpdateReady(listener) {
    let fired = false;
    const fire = () => {
      if (fired) return;
      fired = true;
      listener();
    };
    const handler = (message: { type?: string }) => {
      if (message?.type === UPDATE_READY) fire();
    };
    chrome.runtime.onMessage.addListener(handler);
    chrome.storage.session
      .get(UPDATE_READY_KEY)
      .then((stored) => stored[UPDATE_READY_KEY] && fire())
      .catch(() => undefined);
    const timer = setInterval(() => orphaned() && fire(), ORPHAN_CHECK_MS);
    return () => {
      clearInterval(timer);
      if (!orphaned()) chrome.runtime.onMessage.removeListener(handler);
    };
  },

  applyUpdate() {
    if (orphaned()) {
      location.reload();
      return;
    }
    void chrome.storage.local.set({ [REOPEN_AFTER_UPDATE_KEY]: true }).finally(() => chrome.runtime.reload());
  },

  fontBaseUrl: chrome.runtime.getURL('/fonts/'),
  isDev: import.meta.env.DEV,
};
