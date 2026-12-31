import { tick } from 'svelte';

import { core, type CoreEvent, type ThreadFilter } from '../core';
import { getUiPlatform } from '../platform';
import { parseSettings, toWire, type AppSettings } from '../settings';

import { effectiveAccountFilter } from './rail';
import { isTransientErrorMessage, sanitizeUserFacingErrorMessage } from './errors';
import { parseThreadKey, threadKey, type ThreadKey } from './model';
import { ACCOUNT_FILTER_KEY, THREAD_LIST_PREFETCH_THRESHOLD_PX, type ListReturnContext, type WorkspaceState, type WorkspaceSurface } from './state.svelte';
import { getToastState } from './toast.svelte';
import type { ViewId } from './views';
import { viewSpec } from '../ui-spec';

export const NO_FILTER: ThreadFilter = { unread: undefined, starred: undefined, has_attachments: undefined };

export async function openAuthTab() {
  await getUiPlatform().openAppTab({ auth: true });
}

/** Loads accounts; false when none is connected yet. */
export async function ensureSession(ws: WorkspaceState): Promise<boolean> {
  ws.authLoading = true;
  try {
    await loadAccounts(ws);
    if (!ws.accountsError) clearSyncError(ws);
  } finally {
    ws.authLoading = false;
  }
  return ws.isAuthenticated;
}

/** With no accounts on screen a failure replaces the page; otherwise it is a toast. */
export async function loadAccounts(ws: WorkspaceState) {
  try {
    ws.accounts = await core.accounts();
    ws.accountsError = null;
    pruneAccountFilter(ws);
  } catch (error) {
    if (ws.accounts.length === 0) {
      ws.accountsError = sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error));
    } else {
      getToastState().show({
        message: `Couldn’t refresh accounts: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`,
        undoable: false,
      });
    }
  }
}

export async function loadSettings(ws: WorkspaceState) {
  const read = ws.settingsSync.beginRead();
  const loaded = parseSettings(await core.settings());
  if (!ws.settingsSync.accepts(read)) return;
  ws.settings = loaded;
  ws.settingsLoaded = true;
}

/** Applies at once, then persists in order; the core echoes SettingsChanged to every other open UI. */
export function updateSettings(ws: WorkspaceState, patch: Partial<AppSettings>): Promise<void> {
  ws.settingsSync.edit();
  ws.settings = { ...ws.settings, ...patch };
  const wire = toWire(ws.settings);
  return ws.settingsSync.enqueue(
    async () => {
      try {
        await core.setSettings(wire);
      } catch (error) {
        getToastState().show({
          message: `Couldn’t save settings: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`,
          undoable: false,
        });
      }
    },
    () => loadSettings(ws).catch(() => undefined),
  );
}

export async function loadMailboxes(ws: WorkspaceState) {
  ws.mailboxes = await core.mailboxes(ws.filteredAccountIds);
}

export async function loadSyncStatus(ws: WorkspaceState) {
  ws.syncStates = await core.syncStates();
  ws.forgetSolvedProblems();
}

export async function loadThreads(ws: WorkspaceState, options: { append?: boolean; resetVisual?: boolean } = {}) {
  if (!ws.isAuthenticated) {
    ws.threads = [];
    ws.threadCursor = null;
    ws.threadHasMore = false;
    ws.threadListLoadingInitial = false;
    ws.threadListLoadingMore = false;
    return;
  }

  const append = options.append ?? false;
  // A view switch briefly leaves the previous list's scroller mounted; its final
  // scroll event must not start an append that supersedes the new view's load.
  if (append && (ws.threadListLoadingInitial || !ws.threadHasMore || ws.threadListLoadingMore)) {
    return;
  }

  const token = ++ws.threadLoadToken;
  const viewId = ws.activeViewId;
  const mailbox = viewSpec(viewId).mailbox;
  if (append) {
    ws.threadListLoadingMore = true;
  } else if (options.resetVisual || ws.threads.length === 0) {
    ws.threadListLoadingInitial = true;
  }

  try {
    // Reloads re-read everything already on screen so rows never vanish under the reader.
    // A list that had reached its end may have grown at the bottom too.
    const loaded = ws.threads.length + (ws.threadHasMore ? 0 : ws.threadPageSize);
    const limit = append ? ws.threadPageSize : Math.max(ws.threadPageSize, loaded);
    const page = await core.threads({
      account_ids: ws.filteredAccountIds,
      mailbox,
      filter: NO_FILTER,
      query: ws.search.trim() || undefined,
      limit,
      cursor: append ? (ws.threadCursor ?? undefined) : undefined,
    });
    if (token !== ws.threadLoadToken || viewId !== ws.activeViewId) {
      return;
    }

    const next = append ? dedupe([...ws.threads, ...page.threads]) : page.threads;
    if (!append && performance.now() < ws.rowsRestoreUntil && addsRows(ws.threads, next)) {
      ws.rowsRestoreUntil = 0;
      ws.animateRows();
    }
    ws.threads = reuseUnchanged(ws.threads, next);
    ws.threadCursor = page.next_cursor ?? null;
    ws.threadHasMore = Boolean(page.next_cursor);
    ws.currentIndex = Math.min(ws.currentIndex, Math.max(0, ws.orderedThreads.length - 1));

    ws.threadListError = null;

    if (!append && ws.isCompanionSurface && !ws.selectedThreadKey && next[0]) {
      // Companion auto-select is not a user open — never auto-mark read.
      await loadThread(ws, threadKey(next[0]), { markRead: false });
    }
  } catch (error) {
    if (token !== ws.threadLoadToken) return;
    const message = sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error));
    if (ws.threads.length === 0) {
      ws.threadListError = message;
    } else {
      getToastState().show({ message: `Couldn’t refresh mail: ${message}`, undoable: false });
    }
  } finally {
    if (token === ws.threadLoadToken) {
      ws.threadListLoadingMore = false;
      ws.threadListLoadingInitial = false;
    }
  }
}

function dedupe<T extends { account_id: string; id: string }>(threads: T[]): T[] {
  const seen = new Set<string>();
  return threads.filter((thread) => {
    const key = threadKey(thread);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

function addsRows<T extends { account_id: string; id: string }>(prev: T[], next: T[]): boolean {
  const known = new Set(prev.map(threadKey));
  return next.some((thread) => !known.has(threadKey(thread)));
}

// Reloads follow every engine change; replacing every row object makes the whole
// list re-render. Reuse unchanged rows so Svelte's keyed each leaves their DOM alone.
function reuseUnchanged<T extends { account_id: string; id: string }>(prev: T[], next: T[]): T[] {
  const prevByKey = new Map(prev.map((thread) => [threadKey(thread), thread]));
  const merged = next.map((thread) => {
    const existing = prevByKey.get(threadKey(thread));
    return existing && JSON.stringify(existing) === JSON.stringify(thread) ? existing : thread;
  });
  const identical = merged.length === prev.length && merged.every((thread, index) => thread === prev[index]);
  return identical ? prev : merged;
}

export async function loadMoreThreads(ws: WorkspaceState) {
  if (ws.showPrimaryDetail || !ws.threadHasMore || ws.threadListLoadingMore || ws.activeViewId === 'drafts') {
    return;
  }

  await loadThreads(ws, { append: true });
}

/** A background navigation never pulls the user out of Settings; it changes where Settings returns to. */
export function showSurface(ws: WorkspaceState, surface: Exclude<WorkspaceSurface, 'settings'>) {
  if (ws.workspaceSurface === 'settings') ws.settingsReturn = surface;
  else ws.workspaceSurface = surface;
}

export async function loadThread(ws: WorkspaceState, key: ThreadKey | null, options: { markRead?: boolean } = {}) {
  const { markRead = true } = options;
  const token = ++ws.threadDetailLoadToken;
  ws.selectedThreadKey = key;
  if (!key) {
    ws.threadDetail = null;
    showSurface(ws, 'list');
    return;
  }
  const { accountId, id } = parseThreadKey(key);

  if (ws.workspaceSurface === 'list') {
    ws.returnContext = captureReturnContext(ws);
  }

  // Never flash the previously opened email while another loads.
  if (ws.threadDetail && threadKey(ws.threadDetail.thread) !== key) {
    ws.threadDetail = null;
  }

  let detail;
  try {
    detail = await core.thread(accountId, id);
  } catch (error) {
    if (token === ws.threadDetailLoadToken) {
      ws.selectedThreadKey = null;
      ws.threadDetail = null;
      showSurface(ws, 'list');
      applySyncError(ws, error, 'Unable to open this conversation.');
    }
    return;
  }
  if (token !== ws.threadDetailLoadToken) {
    return;
  }
  ws.threadDetail = detail;
  showSurface(ws, 'focus');
  if (detail && !ws.composer) {
    // A reply left unsent here reopens under the thread.
    void core.threadDraft(accountId, id).then((draft) => {
      const surface = ws.workspaceSurface === 'settings' ? ws.settingsReturn : ws.workspaceSurface;
      const showing = surface === 'focus' && ws.selectedThreadKey === key;
      if (draft && showing && token === ws.threadDetailLoadToken && !ws.composer) {
        ws.composer = { mode: 'Reply', draft };
      }
    });
  }
  if (markRead && detail?.thread.unread) {
    // Opening a thread marks it read (Gmail parity); the engine applies it locally first.
    detail.thread.unread = false;
    void core.perform(accountId, [id], 'MarkRead').catch((error) => applySyncError(ws, error, 'Unable to mark read.'));
  }
}

/** Opens a thread in the reader, keeping the list cursor on it when it is listed. */
export async function openThread(ws: WorkspaceState, key: ThreadKey) {
  const index = ws.orderedThreads.findIndex((thread) => threadKey(thread) === key);
  if (index >= 0) {
    ws.currentIndex = index;
  }
  if (ws.workspaceSurface === 'list') {
    ws.returnContext = captureReturnContext(ws);
  }
  ws.selectedThreadKey = key;
  showSurface(ws, 'focus');
  await loadThread(ws, key);
}

/** Re-reads the open thread without the side effects of opening it; also while Settings is up over it. */
export async function reloadOpenThread(ws: WorkspaceState) {
  const key = ws.selectedThreadKey;
  const surface = ws.workspaceSurface === 'settings' ? ws.settingsReturn : ws.workspaceSurface;
  if (surface !== 'focus' || !key || !ws.threadDetail) {
    return;
  }
  const { accountId, id } = parseThreadKey(key);
  const detail = await core.thread(accountId, id);
  if (ws.selectedThreadKey === key && detail) {
    ws.threadDetail = detail;
  }
}

/** Leaving a draft keeps it when anything's written in it and drops it otherwise. */
export function settleComposer(ws: WorkspaceState) {
  const edited = ws.composerEdited;
  ws.composerEdited = false;
  if (ws.timers.draftSave) {
    clearTimeout(ws.timers.draftSave);
    ws.timers.draftSave = null;
  }
  const draft = ws.composer?.draft;
  ws.composer = null;
  if (draft) {
    void core.closeDraft(draft, edited).catch((error: unknown) => {
      const message = sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error));
      if (edited) getToastState().show({ message: `Couldn’t save draft: ${message}`, undoable: false }, 4000);
    });
  }
}

export async function loadDrafts(ws: WorkspaceState) {
  const drafts = await core.drafts(ws.filteredAccountIds);
  ws.drafts = drafts.sort((left, right) => right.updated_at - left.updated_at);
}

export async function loadSnippets(ws: WorkspaceState) {
  ws.snippets = await core.snippets([]);
}

export async function refreshSurfaceData(ws: WorkspaceState) {
  await Promise.all([
    loadMailboxes(ws),
    ws.activeViewId === 'drafts' ? Promise.resolve() : loadThreads(ws),
    loadDrafts(ws),
    loadSyncStatus(ws),
    loadSnippets(ws),
  ]);
}

/** Asks the engine to catch up with Gmail now (window focus, reconnect, manual refresh). */
export function refresh(ws: WorkspaceState) {
  if (ws.isAuthenticated) {
    void core.refresh();
  }
}

/** Engine events drive every reload; bursts during sync collapse into one read. */
export function handleCoreEvent(ws: WorkspaceState, event: CoreEvent) {
  switch (event.type) {
    case 'AccountsChanged':
      void loadAccounts(ws).then(() => {
        scheduleMetaReload(ws);
        void loadSnippets(ws).catch(() => undefined);
      });
      return;
    case 'MailboxesChanged':
      scheduleMetaReload(ws);
      return;
    case 'ThreadsChanged':
      scheduleThreadsReload(ws);
      scheduleMetaReload(ws);
      return;
    case 'SettingsChanged':
      ws.settingsRevision += 1;
      void loadSettings(ws).catch(() => undefined);
      return;
    case 'DraftsChanged':
      void loadDrafts(ws);
      // Drafts of new mail are rows in the inbox.
      if (ws.activeViewId === 'inbox') scheduleThreadsReload(ws);
      return;
    case 'SyncStateChanged':
      ws.syncStates = [...ws.syncStates.filter((state) => state.account_id !== event.state.account_id), event.state];
      ws.forgetSolvedProblems();
      if (event.state.status === 'idle') clearSyncError(ws);
      return;
    case 'SendFailed':
      getToastState().show({ message: `Couldn’t send: ${sanitizeUserFacingErrorMessage(event.error)}`, undoable: false });
      return;
    // AuthExpired is followed by AccountsChanged, which brings up the sign-in gate.
    case 'AuthExpired':
    case 'NewMail':
    case 'SnoozeWoke':
      return;
  }
}

function scheduleThreadsReload(ws: WorkspaceState) {
  if (ws.timers.threadsReload) return;
  ws.timers.threadsReload = setTimeout(() => {
    ws.timers.threadsReload = null;
    if (ws.activeViewId === 'drafts') return;
    // Don't yank a scrolled list out from under the user; reload once back at the top.
    if (ws.workspaceSurface === 'list' && ws.threadListScroller && ws.threadListScroller.scrollTop > 24) {
      ws.pendingThreadListRefresh = true;
      if (!ws.threadHasMore) appendFromLastRow(ws);
    } else {
      void loadThreads(ws);
    }
    void reloadOpenThread(ws);
  }, 150);
}

// At the end of the local list the engine fetches older mail from Gmail; append it as it lands.
function appendFromLastRow(ws: WorkspaceState) {
  const last = ws.threads[ws.threads.length - 1];
  if (!last || ws.threadListLoadingMore) return;
  ws.threadCursor = { last_message_at: last.last_message_at, account_id: last.account_id, thread_id: last.id };
  ws.threadHasMore = true;
  void loadThreads(ws, { append: true });
}

function scheduleMetaReload(ws: WorkspaceState) {
  if (ws.timers.metaReload) return;
  ws.timers.metaReload = setTimeout(() => {
    ws.timers.metaReload = null;
    void loadMailboxes(ws).catch(() => undefined);
  }, 300);
}

export function captureReturnContext(ws: WorkspaceState): ListReturnContext {
  return {
    viewId: ws.activeViewId,
    scrollTop: ws.threadListScroller?.scrollTop ?? 0,
    selectedThreadKey: ws.selectedThreadKey,
  };
}

export async function restoreListContext(ws: WorkspaceState) {
  ws.workspaceSurface = 'list';
  await tick();
  const context = ws.returnContext;
  if (ws.threadListScroller && context && context.viewId === ws.activeViewId) {
    ws.threadListScroller.scrollTop = context.scrollTop;
  }
}

function storeAccountFilter(ws: WorkspaceState, ids: string[]) {
  ws.accountFilter = ids;
  localStorage.setItem(ACCOUNT_FILTER_KEY, JSON.stringify(ids));
}

/** Keeps the stored filter equal to the effective one, so a removed account can't leave a hidden selection behind. */
function pruneAccountFilter(ws: WorkspaceState) {
  if (ws.accounts.length === 0) return;
  const effective = effectiveAccountFilter(ws.accountFilter, ws.accounts);
  if (effective.join() !== ws.accountFilter.join()) storeAccountFilter(ws, effective);
}

/**
 * The one way to switch accounts (rail, ⌘-click, g digits, All): always stores `ids`, and when the
 * visible accounts change, behaves like any view change (clears the selection, leaves the reader and composer).
 */
export async function setAccountFilter(ws: WorkspaceState, ids: string[]) {
  const before = effectiveAccountFilter(ws.accountFilter, ws.accounts).join();
  storeAccountFilter(ws, ids);
  if (effectiveAccountFilter(ids, ws.accounts).join() === before) return;
  ws.selection.clear();
  await Promise.all([loadMailboxes(ws), selectView(ws, ws.activeViewId, { search: ws.search })]);
}

/** Searches all mail and remembers the query for the search screen's recent list. */
export async function runSearch(ws: WorkspaceState, query: string) {
  const search = query.trim();
  if (!search) return;
  void core.rememberSearch(search).catch(() => {});
  await selectView(ws, 'all', { search });
}

/** Picking the folder whose list is already showing does nothing, so it doesn't reload and flicker. */
export function showingView(ws: WorkspaceState, viewId: ViewId): boolean {
  return ws.activeViewId === viewId && !ws.search && ws.workspaceSurface === 'list';
}

export async function selectView(ws: WorkspaceState, viewId: ViewId, options: { search?: string } = {}) {
  ws.threadDetailLoadToken += 1;
  ws.activeViewId = viewId;
  ws.search = options.search ?? '';
  // Results keep the search input in place of the top bar.
  ws.searchOpen = Boolean(options.search);
  // Views never share rows: clear immediately so the previous view's threads
  // can't render under the new tab while its fetch is in flight.
  ws.threads = [];
  ws.threadListError = null;
  ws.threadCursor = null;
  ws.threadHasMore = true;
  ws.threadListLoadingInitial = viewId !== 'drafts';
  ws.selectedThreadKey = null;
  settleComposer(ws);
  ws.threadDetail = null;
  ws.returnContext = null;
  ws.workspaceSurface = 'list';
  ws.currentIndex = 0;

  if (viewId === 'drafts') {
    ws.threadHasMore = false;
    await loadDrafts(ws);
    return;
  }

  await loadThreads(ws, { resetVisual: true });
}

/**
 * Central error → banner applier. Offline-class failures render as a soft warning
 * (Bolty keeps serving the local cache); everything else is a hard error.
 */
export function applySyncError(ws: WorkspaceState, error: unknown, fallback: string) {
  const raw = error instanceof Error ? error.message : fallback;
  const transient = (error instanceof Error && error.name === 'Offline') || isTransientErrorMessage(raw);
  ws.bannerTone = transient ? 'warning' : 'error';
  ws.syncMessage = sanitizeUserFacingErrorMessage(raw || fallback);
}

export function clearSyncError(ws: WorkspaceState) {
  ws.bannerTone = 'info';
  ws.syncMessage = '';
}

/** `loginHint` preselects that Google account, to sign a signed-out account in again. */
export async function connectAccount(ws: WorkspaceState, loginHint?: string) {
  ws.accountConnectInFlight = true;
  try {
    await core.connectAccount(loginHint);
    await loadAccounts(ws);
    await refreshSurfaceData(ws);
    clearSyncError(ws);
    if (ws.workspaceSurface !== 'settings') ws.workspaceSurface = 'list';
  } catch (error) {
    if (!(error instanceof Error && error.name === 'Cancelled')) {
      applySyncError(ws, error, 'Unable to connect Gmail.');
    }
  } finally {
    ws.accountConnectInFlight = false;
  }
}

export async function disconnectAccount(ws: WorkspaceState, accountId: string) {
  await core.disconnectAccount(accountId);
  ws.threadDetailLoadToken += 1;
  ws.composer = null;
  ws.threadDetail = null;
  ws.selectedThreadKey = null;
  ws.settingsReturn = 'list';
  if (ws.workspaceSurface !== 'settings') ws.workspaceSurface = 'list';
  try {
    if (await ensureSession(ws)) {
      await refreshSurfaceData(ws);
    } else {
      ws.workspaceSurface = 'list';
    }
  } catch (error) {
    applySyncError(ws, error, 'Unable to refresh after removing the account.');
  }
}

export async function logoutActiveAccount(ws: WorkspaceState) {
  if (ws.activeAccountId) {
    await disconnectAccount(ws, ws.activeAccountId);
  }
}

/** Shows the new order at once, then persists it; a failed write reloads the stored order. */
export async function reorderAccounts(ws: WorkspaceState, ids: string[]) {
  const byId = new Map(ws.accounts.map((account) => [account.id, account]));
  ws.accounts = ids.flatMap((id) => byId.get(id) ?? []);
  try {
    await core.setAccountOrder(ids);
  } catch (error) {
    getToastState().show({
      message: `Couldn’t reorder accounts: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`,
      undoable: false,
    });
    await loadAccounts(ws);
  }
}

export function onConnectivityChange(ws: WorkspaceState) {
  ws.offline = !navigator.onLine;
  if (!ws.offline) {
    refresh(ws);
  }
}

export function maybeLoadMoreOnScroll(ws: WorkspaceState) {
  const scroller = ws.threadListScroller;
  if (!scroller || ws.showPrimaryDetail) {
    return;
  }

  const remaining = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
  if (remaining < THREAD_LIST_PREFETCH_THRESHOLD_PX) {
    void loadMoreThreads(ws);
  }

  if (ws.pendingThreadListRefresh && scroller.scrollTop < 24 && !ws.threadListLoadingMore) {
    ws.pendingThreadListRefresh = false;
    void loadThreads(ws);
  }
}
