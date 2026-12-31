// A page ahead of the store's extension tells every user to update it, so production waits until the store serves the version this page needs.
import { EXTENSION_ID, WEB_PROTOCOL, WEB_PROTOCOL_SINCE } from '@bolty/bridge';

const UPDATE_URL = `https://clients2.google.com/service/update2/crx?response=updatecheck&acceptformat=crx3&prodversion=140.0&x=${encodeURIComponent(`id=${EXTENSION_ID}&uc`)}`;

const parts = (version: string) => version.split('.').map(Number);
const atLeast = (version: string, min: string) => {
  const [a, b] = [parts(version), parts(min)];
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    if ((a[i] ?? 0) !== (b[i] ?? 0)) return (a[i] ?? 0) > (b[i] ?? 0);
  }
  return true;
};

const response = await fetch(UPDATE_URL);
const published = (await response.text()).match(/<updatecheck[^>]*\sversion="([\d.]+)"/)?.[1];
if (!response.ok || !published) {
  console.error(`Couldn't read the Chrome Web Store's Bolty version (HTTP ${response.status}).`);
  process.exit(1);
}
if (!atLeast(published, WEB_PROTOCOL_SINCE)) {
  console.error(
    `The store serves Bolty ${published}, but this page speaks web protocol ${WEB_PROTOCOL}, which needs ${WEB_PROTOCOL_SINCE}. ` +
      'Redeploy once the store approves it.',
  );
  process.exit(1);
}
console.log(`Store serves Bolty ${published}; protocol ${WEB_PROTOCOL} needs ${WEB_PROTOCOL_SINCE}.`);
