import { describe, expect, it } from 'vitest';

import {
  clearFocusHistoryState,
  focusHistoryState,
  focusHistoryThread,
  focusHistoryWriteMode,
} from './navigation-history';
import { threadKey } from './model';

describe('reader navigation history', () => {
  it('clears the current reader marker when Escape returns to the list', () => {
    const focused = focusHistoryState({ retained: true }, threadKey({ account_id: 'acct-1', id: 'thread-1' }));

    const list = clearFocusHistoryState(focused);

    expect(list).toEqual({ retained: true });
    expect(focusHistoryThread(list)).toBeNull();
  });

  it('replaces an existing reader entry when navigating between threads', () => {
    expect(focusHistoryWriteMode(focusHistoryState({}, threadKey({ account_id: 'acct-1', id: 'thread-1' })))).toBe('replace');
    expect(focusHistoryWriteMode({})).toBe('push');
  });
});
