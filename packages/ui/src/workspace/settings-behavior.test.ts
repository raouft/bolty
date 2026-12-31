import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { WorkspaceState } from './state.svelte';

const { callCore } = vi.hoisted(() => ({ callCore: vi.fn() }));

vi.mock('./toast.svelte', () => ({ getToastState: () => ({ show: vi.fn(), dismiss: vi.fn() }) }));
vi.mock('../platform', () => ({ getUiPlatform: () => ({ isDev: false, callCore }) }));

import { DEFAULT_SETTINGS } from '../settings';
import { UI_SPEC } from '../ui-spec';

import { closeSettings, goHome, openSettings, sendCurrentDraft } from './actions';
import { loadSettings, updateSettings } from './loaders';
import { SettingsSync } from './settings-sync';
import { createShortcutController } from './shortcuts';

type FakeState = Record<string, unknown>;

function fakeState(overrides: FakeState = {}): WorkspaceState {
  return {
    isAuthenticated: true,
    settings: { ...DEFAULT_SETTINGS },
    settingsLoaded: false,
    settingsSync: new SettingsSync(),
    settingsReturn: 'list',
    workspaceSurface: 'list',
    returnContext: null,
    activeViewId: 'inbox',
    selectedThreadKey: null,
    threadListScroller: null,
    orderedThreads: [{}, {}, {}],
    currentIndex: 0,
    commandMenuOpen: false,
    heldKeys: null,
    whenPicker: null,
    helpOpen: false,
    openMenu: null,
    composer: null,
    timers: { draftSave: null, undoSend: null },
    ...overrides,
  } as unknown as WorkspaceState;
}

function controllerFor(ws: WorkspaceState, backToList = vi.fn()) {
  return createShortcutController({
    ws,
    selection: { count: 0, keys: new Set() } as never,
    undo: {} as never,
    goView: vi.fn(),
    backToList,
    toggleTheme: vi.fn(),
    toggleAvatars: vi.fn(),
    toggleAutocomplete: vi.fn(),
  });
}

const key = (init: { key: string; metaKey?: boolean }) =>
  ({ metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, code: '', target: null, preventDefault: vi.fn(), ...init }) as unknown as KeyboardEvent;

beforeEach(() => {
  vi.stubGlobal('HTMLElement', class {});
  callCore.mockReset();
});

describe('settings surface', () => {
  it('opens from a mail surface and returns to it', async () => {
    const ws = fakeState({ workspaceSurface: 'focus' });
    openSettings(ws);
    expect(ws.workspaceSurface).toBe('settings');
    expect(ws.settingsReturn).toBe('focus');
    await closeSettings(ws);
    expect(ws.workspaceSurface).toBe('focus');
  });

  it('keeps only the palette, ? and Esc while open', () => {
    const ws = fakeState({ workspaceSurface: 'settings' });
    const { handleKeydown } = controllerFor(ws);

    handleKeydown(key({ key: 'j' }));
    expect(ws.currentIndex).toBe(0);

    handleKeydown(key({ key: '?' }));
    expect(ws.helpOpen).toBe(true);
    handleKeydown(key({ key: 'Escape' }));
    expect(ws.helpOpen).toBe(false);
    expect(ws.workspaceSurface).toBe('settings');

    handleKeydown(key({ key: 'k', metaKey: true }));
    expect(ws.commandMenuOpen).toBe(true);
  });

  it('leaves on Esc and opens on ⌘,', async () => {
    const ws = fakeState();
    const { handleKeydown } = controllerFor(ws);

    handleKeydown(key({ key: ',', metaKey: true }));
    expect(ws.workspaceSurface).toBe('settings');

    handleKeydown(key({ key: 'Escape' }));
    await vi.waitFor(() => expect(ws.workspaceSurface).toBe('list'));
  });

  it('lists Settings in the palette', () => {
    const entry = UI_SPEC.palette.find((candidate) => candidate.action === 'OpenSettings');
    expect(entry?.label).toBe('Settings');
  });
});

describe('settings persistence', () => {
  it('parses what the core returns', async () => {
    callCore.mockResolvedValueOnce({ theme: 'light', undo_send: '20' });
    const ws = fakeState();
    await loadSettings(ws);
    expect(ws.settings).toEqual({ ...DEFAULT_SETTINGS, theme: 'light', undo_send: '20' });
    expect(ws.settingsLoaded).toBe(true);
  });

  it('applies a change at once and writes the whole object', async () => {
    callCore.mockResolvedValue(undefined);
    const ws = fakeState();
    const saving = updateSettings(ws, { notifications: false });
    expect(ws.settings.notifications).toBe(false);
    await saving;
    expect(callCore).toHaveBeenCalledWith('setSettings', [
      { ...DEFAULT_SETTINGS, notifications: false },
    ]);
  });
});

describe('send delay', () => {
  it('uses the undo-send choice from settings', async () => {
    callCore.mockImplementation(async (method: string) => (method === 'sendDraft' ? { id: 'draft-1' } : undefined));
    const draft = { id: 'draft-1', account_id: 'a', thread_id: undefined, body_text: '', attachments: [] };
    const ws = fakeState({
      settings: { ...DEFAULT_SETTINGS, undo_send: '30' },
      composer: { mode: 'New', draft },
      composerEdited: false,
    });
    await sendCurrentDraft(ws);
    expect(callCore).toHaveBeenCalledWith('sendDraft', [draft, 30_000]);
  });
});

describe('rail home', () => {
  it('settles an open draft instead of leaving it live behind the list', async () => {
    callCore.mockResolvedValue(undefined);
    const draft = { id: 'draft-1', account_id: 'a', thread_id: undefined, to: 'x@example.com', body_text: 'hi', attachments: [] };
    const ws = fakeState({ workspaceSurface: 'compose', composer: { mode: 'New', draft }, composerEdited: true });
    await goHome(ws);
    expect(ws.composer).toBeNull();
    expect(ws.workspaceSurface).toBe('list');
    expect(callCore).not.toHaveBeenCalledWith('sendDraft', expect.anything());
  });
});

describe('keys typed while a reply opens', () => {
  const draft = { id: 'draft-1', account_id: 'a', thread_id: 't', to: 'x@example.com', cc: '', body_text: '', attachments: [] };
  const open = { workspaceSurface: 'focus', selectedThreadKey: 'a:t', threadDetail: { thread: { id: 't' } } };

  it('are held for a new reply', async () => {
    callCore.mockResolvedValue(draft);
    const ws = fakeState(open);
    const { run, handleKeydown } = controllerFor(ws);
    const opening = run('Reply');
    handleKeydown(key({ key: 'h' }));
    await opening;
    expect(ws.heldKeys).toBe('h');
  });

  it('are left alone when it is already open', async () => {
    callCore.mockResolvedValue(draft);
    const ws = fakeState({ ...open, composer: { mode: 'Reply', draft } });
    await controllerFor(ws).run('Reply');
    expect(ws.composer?.draft.id).toBe('draft-1');
    expect(ws.heldKeys).toBeNull();
  });
});

describe('Esc in the composer', () => {
  const draft = { id: 'draft-1', account_id: 'a', to: 'x@example.com', body_text: 'hi', attachments: [] };

  it('leaves a reply and its thread for the list, saving the draft', async () => {
    callCore.mockResolvedValue(undefined);
    const backToList = vi.fn();
    const ws = fakeState({ workspaceSurface: 'focus', threadDetail: {}, composer: { mode: 'Reply', draft }, composerEdited: true });
    controllerFor(ws, backToList).handleKeydown(key({ key: 'Escape' }));
    await vi.waitFor(() => expect(backToList).toHaveBeenCalledOnce());
    expect(ws.composer).toBeNull();
    expect(callCore).toHaveBeenCalledWith('closeDraft', [draft, true]);
  });

  it('returns from new mail to the thread it was started on', async () => {
    callCore.mockResolvedValue(undefined);
    const backToList = vi.fn();
    const ws = fakeState({ workspaceSurface: 'compose', threadDetail: {}, composer: { mode: 'New', draft } });
    controllerFor(ws, backToList).handleKeydown(key({ key: 'Escape' }));
    await vi.waitFor(() => expect(ws.workspaceSurface).toBe('focus'));
    expect(backToList).not.toHaveBeenCalled();
  });
});
