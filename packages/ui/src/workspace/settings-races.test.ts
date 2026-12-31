import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { WorkspaceState } from './state.svelte';

const { callCore } = vi.hoisted(() => ({ callCore: vi.fn() }));

vi.mock('./toast.svelte', () => ({ getToastState: () => ({ show: vi.fn(), dismiss: vi.fn() }) }));
vi.mock('../platform', () => ({ getUiPlatform: () => ({ isDev: false, callCore }) }));

import { DEFAULT_SETTINGS } from '../settings';

import { threadKey } from './model';
import { disconnectAccount, loadSettings, loadThread, reloadOpenThread, updateSettings } from './loaders';
import { SettingsSync } from './settings-sync';
import { applyLoad, isDirty, saveBuffer } from './signature-buffer';

function fakeState(overrides: Record<string, unknown> = {}): WorkspaceState {
  return {
    settings: { ...DEFAULT_SETTINGS },
    settingsLoaded: false,
    settingsSync: new SettingsSync(),
    settingsReturn: 'list',
    workspaceSurface: 'list',
    returnContext: null,
    activeViewId: 'inbox',
    selectedThreadKey: null,
    threadDetail: null,
    threadDetailLoadToken: 0,
    threadListScroller: null,
    composer: null,
    ...overrides,
  } as unknown as WorkspaceState;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((res, rej) => ((resolve = res), (reject = rej)));
  return { promise, resolve, reject };
}

beforeEach(() => {
  callCore.mockReset();
});

describe('stale settings reads', () => {
  it('discards a reload that started before a local edit', async () => {
    const read = deferred<unknown>();
    const reads = [read.promise, Promise.resolve({ ...DEFAULT_SETTINGS, notifications: false })];
    callCore.mockImplementation((method: string) => (method === 'settings' ? reads.shift() : Promise.resolve(undefined)));
    const ws = fakeState();

    const reloading = loadSettings(ws);
    const saving = updateSettings(ws, { notifications: false });
    read.resolve({ ...DEFAULT_SETTINGS, notifications: true });
    await reloading;
    await saving;

    expect(ws.settings.notifications).toBe(false);
  });

  it('does not apply a read while a write is still queued', async () => {
    const write = deferred<void>();
    callCore.mockImplementation((method: string) => {
      if (method === 'setSettings') return write.promise;
      return Promise.resolve({ ...DEFAULT_SETTINGS, theme: 'light' });
    });
    const ws = fakeState();

    const saving = updateSettings(ws, { notifications: false });
    await loadSettings(ws);
    expect(ws.settings.theme).toBe(DEFAULT_SETTINGS.theme);

    write.resolve();
    await saving;
  });

  it('discards a read that began mid-queue even if it finishes after the final reload', async () => {
    const writes = [deferred<void>(), deferred<void>()];
    const staleRead = deferred<unknown>();
    let settingsReads = 0;
    callCore.mockImplementation((method: string) => {
      if (method === 'setSettings') return writes.shift()!.promise;
      settingsReads += 1;
      if (settingsReads === 1) return staleRead.promise;
      return Promise.resolve({ ...DEFAULT_SETTINGS, notifications: false, sender_avatars: false });
    });
    const ws = fakeState();
    const first = [writes[0], writes[1]];

    const one = updateSettings(ws, { notifications: false });
    const two = updateSettings(ws, { sender_avatars: false });
    await Promise.resolve();
    first[0].resolve();
    await Promise.resolve();
    const echoRead = loadSettings(ws);
    first[1].resolve();
    await Promise.all([one, two]);
    staleRead.resolve({ ...DEFAULT_SETTINGS, notifications: false, sender_avatars: true });
    await echoRead;

    expect(ws.settings.sender_avatars).toBe(false);
  });

  it('lets only the newest read apply', async () => {
    const older = deferred<unknown>();
    const reads = [older.promise, Promise.resolve({ ...DEFAULT_SETTINGS, theme: 'light' })];
    callCore.mockImplementation(() => reads.shift());
    const ws = fakeState();

    const first = loadSettings(ws);
    await loadSettings(ws);
    older.resolve({ ...DEFAULT_SETTINGS, theme: 'dark' });
    await first;

    expect(ws.settings.theme).toBe('light');
  });

  it('reloads once after the writes settle, so a dropped event cannot leave the UI stale', async () => {
    callCore.mockImplementation((method: string) =>
      method === 'settings' ? Promise.resolve({ ...DEFAULT_SETTINGS, notifications: false, undo_send: '30' }) : Promise.resolve(undefined),
    );
    const ws = fakeState();

    await updateSettings(ws, { notifications: false });
    await updateSettings(ws, { sender_avatars: false });

    expect(callCore.mock.calls.filter(([method]) => method === 'settings')).toHaveLength(2);
    expect(ws.settings.undo_send).toBe('30');
  });

  it('writes in edit order', async () => {
    const first = deferred<void>();
    const order: unknown[] = [];
    callCore.mockImplementation((method: string, args: unknown[]) => {
      if (method !== 'setSettings') return Promise.resolve(DEFAULT_SETTINGS);
      order.push((args[0] as { notifications: boolean }).notifications);
      return order.length === 1 ? first.promise : Promise.resolve();
    });
    const ws = fakeState();

    const one = updateSettings(ws, { notifications: false });
    const two = updateSettings(ws, { notifications: true });
    await Promise.resolve();
    expect(order).toEqual([false]);
    first.resolve();
    await Promise.all([one, two]);
    expect(order).toEqual([false, true]);
  });
});

describe('signature buffer', () => {
  it('saves to the account the buffer belongs to', async () => {
    callCore.mockResolvedValue(undefined);
    const saved = await saveBuffer({ accountId: 'a', text: '  Best, A  ', saved: '' });
    expect(callCore).toHaveBeenCalledWith('setSignature', ['a', 'Best, A']);
    expect(saved).toEqual({ accountId: 'a', text: '  Best, A  ', saved: 'Best, A' });
  });

  it('stays dirty when the write fails', async () => {
    callCore.mockRejectedValue(new Error('offline'));
    const buffer = { accountId: 'a', text: 'Best', saved: '' };
    await expect(saveBuffer(buffer)).rejects.toThrow('offline');
    expect(isDirty(buffer)).toBe(true);
  });

  it('drops a load for an account that is no longer selected', () => {
    const current = { accountId: 'a', text: 'mine', saved: 'mine' };
    expect(applyLoad(current, 'b', 'c', 'stale')).toBe(current);
    expect(applyLoad(current, 'b', 'b', 'theirs')).toEqual({ accountId: 'b', text: 'theirs', saved: 'theirs' });
  });

  it('never replaces unsaved typing with another account', () => {
    const typing = { accountId: 'a', text: 'draft', saved: 'old' };
    expect(applyLoad(typing, 'b', 'b', 'theirs')).toBe(typing);
    const flushed = { accountId: 'a', text: 'draft', saved: 'draft' };
    expect(applyLoad(flushed, 'b', 'b', 'theirs')).toEqual({ accountId: 'b', text: 'theirs', saved: 'theirs' });
  });

  it('keeps unsaved typing over a refresh of the same account', () => {
    const typing = { accountId: 'a', text: 'draft', saved: 'old' };
    expect(applyLoad(typing, 'a', 'a', 'other ui')).toBe(typing);
    const clean = { accountId: 'a', text: 'old', saved: 'old' };
    expect(applyLoad(clean, 'a', 'a', 'other ui')).toEqual({ accountId: 'a', text: 'other ui', saved: 'other ui' });
  });
});

describe('thread load while Settings is open', () => {
  const detail = { thread: { account_id: 'a', id: 't', unread: false }, messages: [] };

  it('keeps Settings and records focus as the return surface', async () => {
    const read = deferred<unknown>();
    callCore.mockImplementation((method: string) => (method === 'thread' ? read.promise : Promise.resolve(null)));
    const ws = fakeState({ workspaceSurface: 'focus' });

    const loading = loadThread(ws, threadKey({ account_id: 'a', id: 't' }));
    ws.workspaceSurface = 'settings';
    ws.settingsReturn = 'list';
    read.resolve(detail);
    await loading;

    expect(ws.workspaceSurface).toBe('settings');
    expect(ws.settingsReturn).toBe('focus');
  });

  it('keeps Settings when the load fails', async () => {
    const read = deferred<unknown>();
    callCore.mockImplementation((method: string) => (method === 'thread' ? read.promise : Promise.resolve(null)));
    const ws = fakeState({ workspaceSurface: 'focus', bannerTone: 'info', syncMessage: '' });

    const loading = loadThread(ws, threadKey({ account_id: 'a', id: 't' }));
    ws.workspaceSurface = 'settings';
    ws.settingsReturn = 'focus';
    read.reject(new Error('gone'));
    await loading;

    expect(ws.workspaceSurface).toBe('settings');
    expect(ws.settingsReturn).toBe('list');
  });
});

describe('reader while Settings is open', () => {
  const detail = (marker: string) => ({ thread: { account_id: 'a', id: 't', unread: false }, messages: [marker] });

  it('refreshes the thread Settings returns to', async () => {
    callCore.mockResolvedValue(detail('new reply'));
    const ws = fakeState({
      workspaceSurface: 'settings',
      settingsReturn: 'focus',
      selectedThreadKey: threadKey({ account_id: 'a', id: 't' }),
      threadDetail: detail('old'),
    });

    await reloadOpenThread(ws);

    expect((ws.threadDetail as unknown as { messages: string[] }).messages).toEqual(['new reply']);
  });

  it('ignores thread events when Settings returns to the list', async () => {
    const ws = fakeState({ workspaceSurface: 'settings', settingsReturn: 'list', selectedThreadKey: 'a:t', threadDetail: detail('old') });
    await reloadOpenThread(ws);
    expect(callCore).not.toHaveBeenCalled();
  });
});

describe('disconnect while Settings is open', () => {
  it('drops the removed account reader and composer and returns to the list', async () => {
    callCore.mockImplementation((method: string) => (method === 'accounts' ? Promise.resolve([{ id: 'b' }]) : Promise.resolve([])));
    const ws = fakeState({
      workspaceSurface: 'settings',
      settingsReturn: 'focus',
      selectedThreadKey: threadKey({ account_id: 'a', id: 't' }),
      threadDetail: { thread: { account_id: 'a', id: 't' }, messages: [] },
      composer: { mode: 'Reply', draft: { id: 'd', account_id: 'a' } },
      isAuthenticated: true,
    });

    await disconnectAccount(ws, 'a');

    expect(ws.workspaceSurface).toBe('settings');
    expect(ws.settingsReturn).toBe('list');
    expect(ws.selectedThreadKey).toBeNull();
    expect(ws.threadDetail).toBeNull();
    expect(ws.composer).toBeNull();
  });
});
