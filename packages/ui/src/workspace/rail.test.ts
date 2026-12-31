import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { AccountSummary } from '../core';

const { callCore, setAccountFilter } = vi.hoisted(() => ({ callCore: vi.fn(), setAccountFilter: vi.fn() }));

vi.mock('./toast.svelte', () => ({ getToastState: () => ({ show: vi.fn(), dismiss: vi.fn() }) }));
vi.mock('../platform', () => ({ getUiPlatform: () => ({ isDev: false, callCore }) }));
vi.mock('./loaders', async (original) => ({ ...(await original<object>()), setAccountFilter }));

import { UI_SPEC } from '../ui-spec';

import { compose } from './actions';
import {
  DRAG_THRESHOLD,
  IDLE_DRAG,
  RAIL_PITCH,
  composeAccountId,
  defaultAccountId,
  dragOffset,
  railAccounts,
  draggedOrder,
  dropIndex,
  effectiveAccountFilter,
  isRailItemActive,
  moveItem,
  railBadge,
  railDragReduce,
  railFilterAfterClick,
  railFilterForSlot,
  railItems,
  type RailDrag,
  type RailDragEvent,
} from './rail';
import { createShortcutController } from './shortcuts';
import type { WorkspaceState } from './state.svelte';

function account(id: string, unread = 0): AccountSummary {
  return { id, email: `${id}@example.com`, display_name: '', avatar_url: undefined, unread_count: unread, last_active_at: 0, needs_sign_in: false };
}

const [a, b, c] = [account('a'), account('b'), account('c')];
const three = [a, b, c];
const only = (id: string) => ({ kind: 'account' as const, account: account(id) });

describe('rail items', () => {
  it('leads with All when there are several accounts', () => {
    expect(railItems(three).map((item) => (item.kind === 'all' ? 'all' : item.account.id))).toEqual(['all', 'a', 'b', 'c']);
  });

  it('has no All with a single account, and that account is always active', () => {
    const items = railItems([a]);
    expect(items).toEqual([{ kind: 'account', account: a }]);
    expect(isRailItemActive(items[0]!, [a], [])).toBe(true);
  });

  it('marks All active only while the filter is empty', () => {
    expect(isRailItemActive({ kind: 'all' }, three, [])).toBe(true);
    expect(isRailItemActive({ kind: 'all' }, three, ['a'])).toBe(false);
    expect(isRailItemActive(only('a'), three, ['a', 'b'])).toBe(true);
    expect(isRailItemActive(only('c'), three, ['a', 'b'])).toBe(false);
    expect(isRailItemActive(only('a'), three, [])).toBe(false);
  });
});

describe('rail clicks', () => {
  it('All clears the filter', () => {
    expect(railFilterAfterClick({ kind: 'all' }, three, ['a'], false)).toEqual([]);
    expect(railFilterAfterClick({ kind: 'all' }, three, ['a'], true)).toEqual([]);
  });

  it('a plain click on an account narrows to it', () => {
    expect(railFilterAfterClick(only('b'), three, ['a', 'c'], false)).toEqual(['b']);
  });

  it('a modified click adds and removes accounts', () => {
    expect(railFilterAfterClick(only('b'), three, [], true)).toEqual(['b']);
    expect(railFilterAfterClick(only('b'), three, ['a'], true)).toEqual(['a', 'b']);
    expect(railFilterAfterClick(only('a'), three, ['a', 'b'], true)).toEqual(['b']);
  });

  it('collapses to All when every account is picked or the last one is dropped', () => {
    expect(railFilterAfterClick(only('c'), three, ['a', 'b'], true)).toEqual([]);
    expect(railFilterAfterClick(only('a'), three, ['a'], true)).toEqual([]);
  });

  it('does no harm with a single account', () => {
    expect(railFilterAfterClick(only('a'), [a], [], false)).toEqual(['a']);
    expect(railFilterAfterClick(only('a'), [a], [], true)).toEqual([]);
  });
});

describe('badges', () => {
  it('hides zero and caps at 99+', () => {
    expect([0, 1, 99, 100, 5000].map(railBadge)).toEqual([null, '1', '99', '99+', '99+']);
  });
});

describe('account shortcuts', () => {
  it('maps 1 to All and 2..9 to accounts in order', () => {
    expect(railFilterForSlot(1, three)).toEqual([]);
    expect(railFilterForSlot(2, three)).toEqual(['a']);
    expect(railFilterForSlot(4, three)).toEqual(['c']);
  });

  it('ignores slots past the connected accounts', () => {
    expect(railFilterForSlot(5, three)).toBeNull();
    expect(railFilterForSlot(9, [a])).toBeNull();
  });

  it('is bound to ⌘1 through ⌘9 in the shared spec', () => {
    for (let slot = 1; slot <= 9; slot += 1) {
      const binding = UI_SPEC.keys.find((k) => k.command && !k.after && k.key === String(slot));
      expect(binding?.action).toEqual({ ShowAccounts: { slot } });
    }
  });

  describe('through the keyboard', () => {
    const press = (handleKeydown: (event: KeyboardEvent) => void, key: string) =>
      handleKeydown({ key, metaKey: true, ctrlKey: false, altKey: false, shiftKey: false, code: '', target: null, preventDefault: vi.fn() } as unknown as KeyboardEvent);

    beforeEach(() => {
      vi.stubGlobal('HTMLElement', class {});
      setAccountFilter.mockReset();
    });

    const controller = (ws: object) =>
      createShortcutController({
        ws: ws as WorkspaceState,
        selection: { count: 0 } as never,
        undo: {} as never,
        goView: vi.fn(),
        backToList: vi.fn(),
        toggleTheme: vi.fn(),
        toggleAvatars: vi.fn(),
        toggleAutocomplete: vi.fn(),
      });

    const fakeWs = (filtered: string[]) => ({
      isAuthenticated: true,
      workspaceSurface: 'list',
      accounts: three,
      filteredAccountIds: filtered,
      heldKeys: null,
      timers: {},
    });

    it('⌘3 shows the second account', async () => {
      const { handleKeydown } = controller(fakeWs([]));
      press(handleKeydown, '3');
      await vi.waitFor(() => expect(setAccountFilter).toHaveBeenCalledWith(expect.anything(), ['b']));
    });

    it('⌘1 clears the filter', async () => {
      const { handleKeydown } = controller(fakeWs(['a']));
      press(handleKeydown, '1');
      await vi.waitFor(() => expect(setAccountFilter).toHaveBeenCalledWith(expect.anything(), []));
    });

    it('⌘7 does nothing with three accounts', async () => {
      const { handleKeydown } = controller(fakeWs([]));
      press(handleKeydown, '7');
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(setAccountFilter).not.toHaveBeenCalled();
    });
  });
});

describe('compose account', () => {
  it('uses the viewed account when exactly one is filtered, else the default', () => {
    expect(composeAccountId(['b'], 'a')).toBe('b');
    expect(composeAccountId([], 'a')).toBe('a');
    expect(composeAccountId(['a', 'b'], 'c')).toBe('c');
    expect(composeAccountId([], null)).toBeNull();
  });

  it('starts new mail from the viewed account', async () => {
    callCore.mockImplementation(async (_method: string, args: unknown[]) => ({
      id: 'draft', account_id: args[0], thread_id: undefined, to: [], cc: [], body_text: '', attachments: [],
    }));
    const ws = { workspaceSurface: 'list', composeAccountId: composeAccountId(['c'], 'a'), composer: null, timers: {} } as unknown as WorkspaceState;
    await compose(ws, 'New');
    expect(callCore).toHaveBeenCalledWith('compose', ['c', 'New', undefined]);
    expect(ws.composer?.draft.account_id).toBe('c');
  });
});

describe('switching accounts', () => {
  const store = new Map<string, string>();
  const mailboxes = vi.fn();

  async function load() {
    vi.resetModules();
    vi.doUnmock('./loaders');
    return import('./loaders');
  }

  const fakeWs = (accountFilter: string[], accounts = three) => ({
    accounts,
    accountFilter,
    activeViewId: 'inbox',
    search: '',
    selection: { clear: vi.fn() },
    isAuthenticated: false,
    timers: {},
  });

  beforeEach(() => {
    store.clear();
    callCore.mockReset();
    callCore.mockResolvedValue([]);
    mailboxes.mockReset();
    vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });
  });

  it('clears the row selection when the visible accounts change', async () => {
    const { setAccountFilter } = await load();
    const ws = fakeWs([]);
    await setAccountFilter(ws as unknown as WorkspaceState, ['b']);
    expect(ws.selection.clear).toHaveBeenCalled();
    expect(ws.accountFilter).toEqual(['b']);
  });

  it('keeps the selection when the visible accounts stay the same', async () => {
    const { setAccountFilter } = await load();
    const ws = fakeWs(['b']);
    await setAccountFilter(ws as unknown as WorkspaceState, ['b']);
    expect(ws.selection.clear).not.toHaveBeenCalled();
  });

  it('All clears a stored filter that no longer narrows anything', async () => {
    const { setAccountFilter } = await load();
    const ws = fakeWs(['a', 'b'], [a, b]);
    await setAccountFilter(ws as unknown as WorkspaceState, []);
    expect(ws.accountFilter).toEqual([]);
    expect(store.get('bolty.accountFilter')).toBe('[]');
  });

  it('drops removed accounts from the stored filter when accounts refresh', async () => {
    const { loadAccounts } = await load();
    const ws = fakeWs(['a', 'b'], three);
    callCore.mockResolvedValue([a, b]);
    await loadAccounts(ws as unknown as WorkspaceState);
    expect(ws.accountFilter).toEqual([]);
    callCore.mockResolvedValue([a, b, account('d')]);
    await loadAccounts(ws as unknown as WorkspaceState);
    expect(effectiveAccountFilter(ws.accountFilter, ws.accounts)).toEqual([]);
  });

  it('forgets ids of accounts that are gone but keeps the live ones', async () => {
    const { loadAccounts } = await load();
    const ws = fakeWs(['a', 'c'], three);
    callCore.mockResolvedValue([a, b]);
    await loadAccounts(ws as unknown as WorkspaceState);
    expect(ws.accountFilter).toEqual(['a']);
  });
});

describe('default account', () => {
  it('is the first account in the user order', () => {
    expect(defaultAccountId(three)).toBe('a');
    expect(defaultAccountId([c, a, b])).toBe('c');
    expect(defaultAccountId([])).toBeNull();
  });
});

describe('reorder math', () => {
  it('moves an item to a slot', () => {
    expect(moveItem(['a', 'b', 'c'], 2, 0)).toEqual(['c', 'a', 'b']);
    expect(moveItem(['a', 'b', 'c'], 0, 2)).toEqual(['b', 'c', 'a']);
    expect(moveItem(['a', 'b', 'c'], 1, 1)).toEqual(['a', 'b', 'c']);
    expect(moveItem(['a', 'b', 'c'], 5, 0)).toEqual(['a', 'b', 'c']);
  });

  it('does not mutate its input', () => {
    const ids = ['a', 'b', 'c'];
    moveItem(ids, 0, 2);
    expect(ids).toEqual(['a', 'b', 'c']);
  });

  it('rounds the pointer offset to the nearest slot and clamps to the accounts', () => {
    expect(dropIndex(1, 0, 3)).toBe(1);
    expect(dropIndex(1, RAIL_PITCH * 0.4, 3)).toBe(1);
    expect(dropIndex(1, RAIL_PITCH * 0.6, 3)).toBe(2);
    expect(dropIndex(1, -RAIL_PITCH * 0.6, 3)).toBe(0);
    expect(dropIndex(1, -500, 3)).toBe(0);
    expect(dropIndex(1, 500, 3)).toBe(2);
  });
});

describe('drag state machine', () => {
  const run = (events: RailDragEvent[], start: RailDrag = IDLE_DRAG) => events.reduce(railDragReduce, start);
  const IDS = ['a', 'b', 'c'];
  const press = (id = 'c', y = 100): RailDragEvent => ({ type: 'press', id, ids: IDS, y });

  it('stays a click below the threshold', () => {
    const state = run([press(), { type: 'move', y: 100 + DRAG_THRESHOLD - 1 }]);
    expect(state.phase).toBe('pressed');
    expect(run([press(), { type: 'release' }])).toEqual(IDLE_DRAG);
  });

  it('lifts past the threshold and tracks the drop slot', () => {
    const state = run([press(), { type: 'move', y: 100 - DRAG_THRESHOLD }]);
    expect(state).toMatchObject({ phase: 'dragging', from: 2, over: 2 });
    expect(run([press(), { type: 'move', y: 100 - 2 * RAIL_PITCH }])).toMatchObject({ phase: 'dragging', over: 0 });
  });

  it('keeps dragging when the pointer returns inside the threshold', () => {
    const state = run([press(), { type: 'move', y: 60 }, { type: 'move', y: 99 }]);
    expect(state).toMatchObject({ phase: 'dragging', over: 2 });
  });

  it('commits on release and settles to idle', () => {
    const committing = run([press(), { type: 'move', y: 100 - 2 * RAIL_PITCH }, { type: 'release' }]);
    expect(committing).toMatchObject({ phase: 'committing', from: 2, over: 0 });
    expect(draggedOrder(committing)).toEqual(['c', 'a', 'b']);
    expect(railDragReduce(committing, { type: 'settle' })).toEqual(IDLE_DRAG);
  });

  it('commits nothing when dropped where it started', () => {
    const committing = run([press(), { type: 'move', y: 90 }, { type: 'move', y: 100 }, { type: 'release' }]);
    expect(draggedOrder(committing)).toBeNull();
  });

  it('cancels from pressed and dragging, but not mid-commit', () => {
    expect(run([press(), { type: 'cancel' }])).toEqual(IDLE_DRAG);
    expect(run([press(), { type: 'move', y: 50 }, { type: 'cancel' }])).toEqual(IDLE_DRAG);
    const committing = run([press(), { type: 'move', y: 50 }, { type: 'release' }]);
    expect(railDragReduce(committing, { type: 'cancel' })).toBe(committing);
  });

  it('ignores a second press while busy and any press with a single account', () => {
    const pressed = run([press()]);
    expect(railDragReduce(pressed, press('a'))).toBe(pressed);
    expect(railDragReduce(IDLE_DRAG, { type: 'press', id: 'a', ids: ['a'], y: 0 })).toEqual(IDLE_DRAG);
  });

  it('cancels when the account list changes mid-drag, and keeps going when it does not', () => {
    const dragging = run([press('b'), { type: 'move', y: 50 }]);
    expect(railDragReduce(dragging, { type: 'accountsChanged', ids: IDS })).toBe(dragging);
    expect(railDragReduce(dragging, { type: 'accountsChanged', ids: ['b', 'c'] })).toEqual(IDLE_DRAG);
    expect(railDragReduce(dragging, { type: 'accountsChanged', ids: ['b', 'a', 'c'] })).toEqual(IDLE_DRAG);
    const pressed = run([press('b')]);
    expect(railDragReduce(pressed, { type: 'accountsChanged', ids: ['a', 'b', 'c', 'd'] })).toEqual(IDLE_DRAG);
  });

  it('commits from the dragged ids, never a stale index', () => {
    const committing = run([press('b'), { type: 'move', y: 100 - RAIL_PITCH }, { type: 'release' }]);
    expect(draggedOrder(committing)).toEqual(['b', 'a', 'c']);
    expect(committing).toMatchObject({ phase: 'committing', id: 'b' });
  });

  it('release commits immediately, and only the committed or original list survives a change', () => {
    const committing = run([press(), { type: 'move', y: 100 - 2 * RAIL_PITCH }, { type: 'release' }]);
    expect(committing.phase).toBe('committing');
    expect(railDragReduce(committing, { type: 'accountsChanged', ids: ['c', 'a', 'b'] })).toBe(committing);
    expect(railDragReduce(committing, { type: 'accountsChanged', ids: IDS })).toBe(committing);
    expect(railDragReduce(committing, { type: 'accountsChanged', ids: ['a', 'c'] })).toEqual(IDLE_DRAG);
  });

  it('lays out a committing drag in its pre-drop order while the slide plays', () => {
    const accounts = [{ id: 'c' }, { id: 'a' }, { id: 'b' }];
    const committing = run([press(), { type: 'move', y: 100 - 2 * RAIL_PITCH }, { type: 'release' }]);
    expect(railAccounts(committing, accounts).map((a) => a.id)).toEqual(IDS);
    expect(railAccounts(IDLE_DRAG, accounts)).toBe(accounts);
  });

  it('offsets: lifted tile follows the pointer within bounds, others open a gap', () => {
    const up = run([press(), { type: 'move', y: 100 - RAIL_PITCH }]);
    expect([0, 1, 2].map((i) => dragOffset(up, i))).toEqual([0, RAIL_PITCH, -RAIL_PITCH]);
    const down = run([press('a', 100), { type: 'move', y: 100 + 2 * RAIL_PITCH }]);
    expect([0, 1, 2].map((i) => dragOffset(down, i))).toEqual([2 * RAIL_PITCH, -RAIL_PITCH, -RAIL_PITCH]);
    expect(dragOffset(run([press(), { type: 'move', y: 100 - 900 }]), 2)).toBe(-2 * RAIL_PITCH);
    expect(dragOffset(IDLE_DRAG, 1)).toBe(0);
  });

  it('a committing tile settles on its slot', () => {
    const committing = run([press(), { type: 'move', y: 100 - RAIL_PITCH + 5 }, { type: 'release' }]);
    expect(dragOffset(committing, 2)).toBe(-RAIL_PITCH);
    expect(dragOffset(committing, 1)).toBe(RAIL_PITCH);
  });
});
