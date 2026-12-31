import { mount, unmount } from 'svelte';

import '@bolty/ui/app.css';
import { BoltyApp, setUiPlatform } from '@bolty/ui';

import { type ExtensionStatus, onLost, probe, returned, webUiPlatform } from './extension';
import Gate from './Gate.svelte';

const target = document.getElementById('app')!;

function showGate(status: Exclude<ExtensionStatus, { state: 'ready' }>) {
  target.replaceChildren();
  mount(Gate, { target, props: { status } });
}

const status = await probe();
if (status.state === 'ready') {
  setUiPlatform(webUiPlatform);
  const app = mount(BoltyApp, { target, props: { surface: 'app' } });
  onLost((lost) => {
    // An updated extension the page is behind: the reload fetches the matching page.
    if (lost.state === 'newer') {
      location.reload();
      return;
    }
    if (lost.state === 'ready') return;
    void unmount(app);
    showGate(lost);
    // Back after a longer update or a disable and enable: the mailbox returns without a click.
    if (lost.state === 'missing') void returned().then(() => location.reload());
  });
} else {
  showGate(status);
}
