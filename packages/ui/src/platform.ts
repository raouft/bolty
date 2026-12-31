import type { CoreEvent } from '@bolty/core-wasm';

/** Everything the shared UI needs from its host. The Chrome extension implements it with browser.* APIs. */
/** `start` opens the app straight into the composer or search. */
export interface AppTabOptions {
  auth?: boolean;
  thread?: string;
  start?: 'compose' | 'search';
}

/** The app tab's `#thread=` / `#start=` link fragment, read back by BoltyApp. */
export function appTabHash(options: AppTabOptions): string {
  if (options.thread) return `thread=${encodeURIComponent(options.thread)}`;
  if (options.start) return `start=${options.start}`;
  return '';
}

export interface UiPlatform {
  /**
   * Invokes a method on the engine's `Core`; rejects with an Error whose `name` is a `CoreErrorName`,
   * or `EngineDown` when the engine crashed and restarting it didn't help.
   */
  callCore(method: string, args: unknown[]): Promise<unknown>;
  /** Subscribes to engine events; returns an unsubscribe function. */
  onCoreEvent(listener: (event: CoreEvent) => void): () => void;
  /** Opens the full app surface in a tab, as the sign-in surface when `auth` is set, on `thread` (a ThreadKey) when given. */
  openAppTab(options?: AppTabOptions): Promise<void>;
  /**
   * Opens a link behind the current page. The toolbar popup closes as soon as it loses focus, so it
   * can't leave this to the browser. Without it, links open the browser's own way.
   */
  openBackgroundTab?(url: string): void;
  /**
   * Adds a Gmail account, or signs `email` back in, on a Google tab of its own. The toolbar popup closes
   * when that tab opens, so the host sees the sign-in through and reports a failure itself.
   */
  signIn?(email?: string): Promise<void>;
  /** URL prefix (trailing slash) serving the bundled Calibre fonts to email frames. */
  fontBaseUrl: string;
  /** Dev builds record UI performance metrics. */
  isDev: boolean;
  /** Replaces a stuck or failed engine and reloads the page. */
  restartEngine(): Promise<void>;
  /** Fires once a newer Bolty is installed and this page needs a restart to use it. */
  onUpdateReady(listener: () => void): () => void;
  applyUpdate(): void;
}

let platform: UiPlatform | null = null;

export function setUiPlatform(next: UiPlatform) {
  platform = next;
}

export function getUiPlatform(): UiPlatform {
  if (!platform) {
    throw new Error('UiPlatform not initialized — call setUiPlatform() before mounting the UI.');
  }
  return platform;
}
