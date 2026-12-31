import type { Settings, Theme, UndoSend } from '@bolty/core-wasm';

/** Core settings after the wire's optional fields are resolved; the only shape the UI and extension hosts handle. */
export interface AppSettings {
  theme: Theme;
  sender_avatars: boolean;
  autocomplete: boolean;
  notifications: boolean;
  undo_send: UndoSend;
  block_trackers: boolean;
  track_opens: boolean;
}

export const UNDO_SEND_OPTIONS: readonly UndoSend[] = ['5', '10', '20', '30'];

export const DEFAULT_SETTINGS: AppSettings = {
  theme: 'dark',
  sender_avatars: true,
  autocomplete: true,
  notifications: true,
  undo_send: '10',
  block_trackers: true,
  track_opens: false,
};

export function parseSettings(raw: Settings): AppSettings {
  return {
    theme: raw.theme ?? DEFAULT_SETTINGS.theme,
    sender_avatars: raw.sender_avatars ?? DEFAULT_SETTINGS.sender_avatars,
    autocomplete: raw.autocomplete ?? DEFAULT_SETTINGS.autocomplete,
    notifications: raw.notifications ?? DEFAULT_SETTINGS.notifications,
    undo_send: raw.undo_send ?? DEFAULT_SETTINGS.undo_send,
    block_trackers: raw.block_trackers ?? DEFAULT_SETTINGS.block_trackers,
    track_opens: raw.track_opens ?? DEFAULT_SETTINGS.track_opens,
  };
}

export function toWire(settings: AppSettings): Settings {
  return { ...settings };
}

export function undoSendMs(undoSend: UndoSend): number {
  return Number(undoSend) * 1000;
}
