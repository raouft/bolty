// Not '@bolty/ui': the background worker loads this file, and Svelte needs a DOM as soon as it is imported.
import { appTabHash, type AppTabOptions } from '@bolty/ui/platform';

// The full app is the web app (apps/web), which reaches this extension's engine over an external port.
export const WEB_APP_URL = new URL(import.meta.env.WXT_WEB_APP_URL);
const WEB_APP_ORIGIN = WEB_APP_URL.origin;

/** Focuses the open workspace tab (or opens one), on `thread` or `start` when given. Sign-in always gets a fresh tab. */
export async function openWorkspaceTab(options: AppTabOptions = {}) {
  const url = WEB_APP_URL.href;
  if (options.auth) {
    await chrome.tabs.create({ url: `${url}?auth=1` });
    return;
  }
  // The workspace opens `#thread=` / `#start=` links on load and on hashchange.
  const hash = appTabHash(options);
  const target = hash ? `${url}#${hash}` : null;
  const [existing] = await chrome.tabs.query({ url: `${WEB_APP_ORIGIN}/*` });
  if (existing?.id) {
    await chrome.tabs.update(existing.id, { active: true, ...(target ? { url: target } : {}) });
    await chrome.windows.update(existing.windowId, { focused: true });
    return;
  }
  await chrome.tabs.create({ url: target ?? url });
}
