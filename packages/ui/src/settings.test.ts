import { describe, expect, it } from 'vitest';

import { DEFAULT_SETTINGS, parseSettings, toWire, undoSendMs } from './settings';

describe('parseSettings', () => {
  it('fills every missing field from the defaults', () => {
    expect(parseSettings({})).toEqual(DEFAULT_SETTINGS);
  });

  it('keeps the values the core sent', () => {
    const parsed = parseSettings({
      theme: 'light',
      sender_avatars: false,
      autocomplete: false,
      notifications: false,
      undo_send: '30',
      block_trackers: false,
      track_opens: true,
    });
    expect(parsed).toEqual({
      theme: 'light',
      sender_avatars: false,
      autocomplete: false,
      notifications: false,
      undo_send: '30',
      block_trackers: false,
      track_opens: true,
    });
  });

  it('round-trips through the wire shape', () => {
    const settings = { ...DEFAULT_SETTINGS, theme: 'light' as const };
    expect(parseSettings(toWire(settings))).toEqual(settings);
  });
});

describe('undoSendMs', () => {
  it('turns the core choice into milliseconds', () => {
    expect(undoSendMs('5')).toBe(5_000);
    expect(undoSendMs('30')).toBe(30_000);
  });
});
