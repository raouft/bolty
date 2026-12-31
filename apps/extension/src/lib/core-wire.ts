// Extension-internal message targets and storage keys; the wire format itself is @bolty/bridge.

export const ENGINE_TARGET = 'bolty.engine';
export const BACKGROUND_TARGET = 'bolty.background';
export const CORE_EVENT = 'bolty.core-event';
export const KEEPALIVE_PORT = 'bolty.keepalive';
export const UPDATE_READY = 'bolty.update-ready';
// storage.session: a newer version is waiting for open pages to close or restart.
export const UPDATE_READY_KEY = 'bolty.updateReady';
// storage.local: the user restarted for an update from a page, so reopen the app afterwards.
export const REOPEN_AFTER_UPDATE_KEY = 'bolty.reopenAfterUpdate';

export interface CoreCall {
  target: typeof ENGINE_TARGET;
  method: string;
  args: unknown;
}

export type BackgroundRequest =
  | { target: typeof BACKGROUND_TARGET; type: 'ensure-engine'; restart?: boolean }
  | { target: typeof BACKGROUND_TARGET; type: 'authorize'; url: string; interactive: boolean }
  | { target: typeof BACKGROUND_TARGET; type: 'sign-in'; email?: string };
