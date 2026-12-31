import { decode, encode, toError, type WireResult } from '@bolty/bridge';

import { ENGINE_TARGET } from './core-wire';

const sendToEngine = (method: string, args: unknown[]) =>
  chrome.runtime.sendMessage({ target: ENGINE_TARGET, method, args: encode(args) }) as Promise<WireResult | undefined>;

// The offscreen document answers as soon as its script runs, so silence past ~2 s means it's wedged.
const RETRY_DELAYS_MS = [100, 250, 500, 1000, 2000];
const RESTART_ATTEMPT = 4;

/**
 * Calls the engine in the offscreen document. While nothing answers (browser just started, the
 * document is still loading, or it crashed) it starts the engine via `ensureEngine` and retries,
 * replacing a document that stays silent or dead. Rejects with `EngineDown` when that fails too.
 */
export async function callEngine(method: string, args: unknown[], ensureEngine: (restart: boolean) => Promise<unknown>) {
  let down = { name: 'EngineDown', message: 'Bolty engine is not running' };
  for (let attempt = 0; ; attempt++) {
    // Rejects with "Receiving end does not exist" when no document is listening.
    const result = await sendToEngine(method, args).catch(() => undefined);
    if (result?.ok) return decode(result.value);
    // A crashed engine is retried like a silent one, so only a restart that fails too reaches the caller.
    if (result && result.error.name !== 'EngineDown') throw toError(result.error);
    if (result) down = result.error;
    if (attempt === RETRY_DELAYS_MS.length) throw toError(down);
    await ensureEngine(attempt === RESTART_ATTEMPT);
    await new Promise((resolve) => setTimeout(resolve, RETRY_DELAYS_MS[attempt]));
  }
}
