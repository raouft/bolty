import type { Core, recipientParts, renderEmail, renderSnippet, splitRecipients } from '@bolty/core-wasm';

import { getUiPlatform } from './platform';

export type * from '@bolty/core-wasm';

type Remote<T> = {
  [K in keyof T as T[K] extends (...args: never[]) => unknown ? K : never]: T[K] extends (...args: infer A) => infer R
    ? (...args: A) => Promise<Awaited<R>>
    : never;
};

/** The engine as the UI sees it. */
export type CoreClient = Omit<Remote<Core>, 'free'> &
  Remote<{ recipientParts: typeof recipientParts; renderEmail: typeof renderEmail; renderSnippet: typeof renderSnippet; splitRecipients: typeof splitRecipients }>;

const engineDownListeners = new Set<(message: string) => void>();

/** Fires when a call finds the engine dead even after the host restarted it. */
export function onEngineDown(listener: (message: string) => void) {
  engineDownListeners.add(listener);
  return () => void engineDownListeners.delete(listener);
}

/** Typed proxy over the host's `callCore`. */
export const core = new Proxy({} as CoreClient, {
  get: (_, method: string) =>
    (...args: unknown[]) =>
      getUiPlatform()
        .callCore(method, args)
        .catch((error: unknown) => {
          if (error instanceof Error && error.name === 'EngineDown') {
            for (const listener of engineDownListeners) listener(error.message);
          }
          throw error;
        }),
});
