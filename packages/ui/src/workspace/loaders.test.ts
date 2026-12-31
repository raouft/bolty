import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { WorkspaceState } from './state.svelte';

const { callCore } = vi.hoisted(() => ({
  callCore: vi.fn(),
}));

vi.mock('../platform', () => ({
  getUiPlatform: () => ({ isDev: false, callCore }),
}));

import { applyThreadAction } from './actions';
import { threadKey } from './model';
import { loadThreads, showingView } from './loaders';

function createListState(): WorkspaceState {
  return {
    activeAccountId: 'account-1',
    isAuthenticated: true,
    activeViewId: 'inbox',
    activeMailboxId: 'inbox',
    threads: [],
    orderedThreads: [],
    threadCursor: null,
    threadHasMore: true,
    threadListLoadingInitial: false,
    threadListLoadingMore: false,
    threadLoadToken: 0,
    threadPageSize: 50,
    search: '',
    selectedThreadKey: null,
    threadDetail: null,
    workspaceSurface: 'list',
    currentIndex: 0,
    isCompanionSurface: false,
  } as unknown as WorkspaceState;
}

describe('loadThreads', () => {
  beforeEach(() => {
    callCore.mockReset();
  });

  it('does not let a stale scroll append strand an initial empty view load', async () => {
    let resolveInitial!: (page: { threads: [] }) => void;
    const initialResult = new Promise<{ threads: [] }>((resolve) => {
      resolveInitial = resolve;
    });
    callCore.mockImplementationOnce(() => initialResult).mockResolvedValueOnce({ threads: [] });

    const ws = createListState();
    const initialLoad = loadThreads(ws, { resetVisual: true });

    expect(ws.threadListLoadingInitial).toBe(true);
    await loadThreads(ws, { append: true });
    expect(callCore).toHaveBeenCalledTimes(1);

    resolveInitial({ threads: [] });
    await initialLoad;

    expect(ws.threads).toEqual([]);
    expect(ws.threadListLoadingInitial).toBe(false);
    expect(ws.threadListLoadingMore).toBe(false);
  });
});

describe('showingView', () => {
  it('is true only for the plain list of that view', () => {
    const ws = createListState();
    expect(showingView(ws, 'inbox')).toBe(true);
    expect(showingView(ws, 'starred')).toBe(false);
    expect(showingView({ ...ws, search: 'invoice' } as WorkspaceState, 'inbox')).toBe(false);
    expect(showingView({ ...ws, workspaceSurface: 'focus' } as WorkspaceState, 'inbox')).toBe(false);
  });
});

describe('applyThreadAction', () => {
  it('shows a restored row at once in a scrolled list', async () => {
    callCore.mockReset();
    const row = { account_id: 'account-1', id: 'thread-1' };
    callCore.mockImplementation(async (method: string) => (method === 'threads' ? { threads: [row] } : undefined));
    const ws = { ...createListState(), threadListScroller: { scrollTop: 400 } } as unknown as WorkspaceState;

    expect(await applyThreadAction(ws, [threadKey(row)], 'Restore')).toBe(true);

    expect(ws.threads).toEqual([row]);
  });
});
