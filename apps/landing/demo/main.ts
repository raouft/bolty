import './clock';
import { mount } from 'svelte';

import '@bolty/ui/app.css';
import './demo.css';
import { BoltyApp, setUiPlatform } from '@bolty/ui';
import { callCore, demoSettings, onCoreEvent } from './core';

const nothing = () => undefined;
const params = new URLSearchParams(location.search);
const base = new URL('./', location.href).href;
if (params.get('theme') === 'dark') {
  demoSettings({ theme: 'dark' });
  document.documentElement.classList.add('dark');
}

// The page can go offline for real demos of that state: `navigator.onLine` is what the app reads.
let online = true;
Object.defineProperty(navigator, 'onLine', { configurable: true, get: () => online });

setUiPlatform({
  callCore,
  onCoreEvent: onCoreEvent as never,
  openAppTab: async () => undefined,
  fontBaseUrl: `${base}assets/`,
  isDev: false,
  restartEngine: async () => undefined,
  onUpdateReady: () => nothing,
  applyUpdate: nothing,
});

mount(BoltyApp, { target: document.getElementById('app')!, props: { surface: params.get('surface') === 'sidepanel' ? 'sidepanel' : 'app' } });

const press = (init: KeyboardEventInit) => {
  const target = document.activeElement && document.activeElement !== document.body ? document.activeElement : window;
  target.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, composed: true, ...init }));
};
window.addEventListener('message', (event) => {
  if (event.source !== parent && event.source !== window) return;
  const data = event.data as { bolty?: string; key?: KeyboardEventInit; theme?: string; online?: boolean };
  if (data?.bolty === 'key') press(data.key!);
  if (data?.bolty === 'theme') demoSettings({ theme: data.theme });
  if (data?.bolty === 'online') {
    online = data.online!;
    window.dispatchEvent(new Event(online ? 'online' : 'offline'));
  }
});
// Tells the page which keys were really pressed in here.
window.addEventListener('keydown', (event) => event.isTrusted && parent.postMessage({ bolty: 'pressed', key: event.key, meta: event.metaKey || event.ctrlKey }, '*'), true);
document.fonts.ready.then(() => requestAnimationFrame(() => parent.postMessage({ bolty: 'ready' }, '*')));
