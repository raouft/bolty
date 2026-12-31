import { mount } from 'svelte';

import '@bolty/ui/app.css';
import { setUiPlatform } from '@bolty/ui';

import { startDevLog } from '$lib/dev-log';
import { chromeUiPlatform } from '$lib/ui-platform';

import App from './App.svelte';

startDevLog('sidepanel');
setUiPlatform(chromeUiPlatform);

mount(App, {
  target: document.getElementById('app')!,
});
