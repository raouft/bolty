import { decode, encode, wireError, type WireResult } from '@bolty/bridge';
import { parseSettings } from '@bolty/ui/settings';

import { BACKGROUND_TARGET, CORE_EVENT, type CoreCall, ENGINE_TARGET, KEEPALIVE_PORT } from '$lib/core-wire';
import { startDevLog } from '$lib/dev-log';

import type { WorkerMessage, WorkerRequest } from './engine-worker';
import EngineWorker from './engine-worker?worker';

const KEEPALIVE_PING_MS = 20_000;
// Lets failed callers receive their response before the dead engine's document is replaced.
const RESTART_DELAY_MS = 2_000;
// A sync that lands several messages chimes once.
const CHIME_GAP_MS = 2_000;

startDevLog('offscreen');

const worker = new EngineWorker();
const send = (request: WorkerRequest) => worker.postMessage(request);
let nextId = 0;
const pending = new Map<number, (result: WireResult) => void>();
let failure: { name: string; message: string } | null = null;

// A dead engine fails every call at once; closing the document lets the next ensureOffscreenDocument start a fresh one.
function fail({ message }: { name: string; message: string }) {
  if (failure) return;
  const error = { name: 'EngineDown', message };
  failure = error;
  for (const respond of pending.values()) respond({ ok: false, error });
  pending.clear();
  setTimeout(() => window.close(), RESTART_DELAY_MS);
}

// Read lazily and dropped on SettingsChanged, so a toggle applies to the next chime.
let notificationsEnabled: Promise<boolean> | null = null;

function notificationsOn() {
  notificationsEnabled ??= new Promise<boolean>((resolve) => {
    const id = nextId++;
    pending.set(id, (result) => {
      if (!result.ok) notificationsEnabled = null;
      resolve(result.ok ? parseSettings(result.value as Parameters<typeof parseSettings>[0]).notifications : true);
    });
    send({ type: 'call', id, method: 'settings', args: [] });
  });
  return notificationsEnabled;
}

let audio: AudioContext | null = null;
let lastChime = 0;

// Two soft sine notes; the service worker can't play audio, so new-mail sounds live here.
function chime() {
  const now = Date.now();
  if (now - lastChime < CHIME_GAP_MS) return;
  lastChime = now;
  audio ??= new AudioContext();
  void audio.resume();
  const start = audio.currentTime;
  [880, 1318.5].forEach((frequency, i) => {
    const at = start + i * 0.12;
    const osc = new OscillatorNode(audio!, { type: 'sine', frequency });
    const gain = new GainNode(audio!, { gain: 0 });
    gain.gain.setValueAtTime(0, at);
    gain.gain.linearRampToValueAtTime(0.18, at + 0.01);
    gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.5);
    osc.connect(gain).connect(audio!.destination);
    osc.start(at);
    osc.stop(at + 0.55);
  });
}

// During interactive sign-in the service worker is idle, so keep it alive until the flow settles.
async function authorizeViaBackground(url: string, interactive: boolean) {
  const port = interactive ? chrome.runtime.connect({ name: KEEPALIVE_PORT }) : null;
  const ping = port ? setInterval(() => port.postMessage('ping'), KEEPALIVE_PING_MS) : null;
  try {
    return (await chrome.runtime.sendMessage({ target: BACKGROUND_TARGET, type: 'authorize', url, interactive })) as WireResult;
  } finally {
    if (ping) clearInterval(ping);
    port?.disconnect();
  }
}

send({ type: 'open', redirectUri: `https://${chrome.runtime.id}.chromiumapp.org/oauth2` });

worker.onerror = (event) => fail({ name: 'Internal', message: event.message || 'Bolty engine crashed' });
worker.onmessageerror = () => fail({ name: 'Internal', message: 'Bolty engine sent an unreadable message' });

worker.onmessage = ({ data }: MessageEvent<WorkerMessage>) => {
  switch (data.type) {
    case 'result': {
      const respond = pending.get(data.id);
      pending.delete(data.id);
      if (!respond) return;
      try {
        respond(data.ok ? { ok: true, value: encode(data.value) } : data);
      } catch (error) {
        respond({ ok: false, error: wireError(error) });
      }
      return;
    }
    case 'event':
      if (data.event.type === 'NewMail') void notificationsOn().then((on) => on && chime());
      if (data.event.type === 'SettingsChanged') notificationsEnabled = null;
      chrome.runtime.sendMessage({ type: CORE_EVENT, event: data.event }).catch(() => undefined);
      return;
    case 'fatal':
      fail(data.error);
      return;
    case 'authorize':
      authorizeViaBackground(data.url, data.interactive)
        .then((result) =>
          send(
            result.ok
              ? { type: 'authorized', id: data.id, url: result.value as string }
              : { type: 'authorized', id: data.id, error: result.error },
          ),
        )
        .catch((error: unknown) => send({ type: 'authorized', id: data.id, error: wireError(error) }));
  }
};

chrome.runtime.onMessage.addListener((message: CoreCall, _sender, sendResponse) => {
  if (message?.target !== ENGINE_TARGET) {
    return false;
  }
  if (failure) {
    sendResponse({ ok: false, error: failure } satisfies WireResult);
    return false;
  }
  const id = nextId++;
  pending.set(id, sendResponse);
  try {
    send({ type: 'call', id, method: message.method, args: decode(message.args) as unknown[] });
  } catch (error) {
    pending.delete(id);
    sendResponse({ ok: false, error: wireError(error) } satisfies WireResult);
  }
  return true;
});
