import { getContext, setContext } from 'svelte';

import type {
  AccountSummary,
  Attachment,
  ComposeMode,
  Draft,
  Mailbox,
  Snippet,
  SyncState,
  ThreadCursor,
  ThreadDetail,
  ThreadSummary,
} from '../core';
import { DEFAULT_SETTINGS, type AppSettings } from '../settings';

import { sanitizeUserFacingErrorMessage } from './errors';
import type { ThreadKey } from './model';
import type { MenuId } from './menus';
import { composeAccountId, defaultAccountId, effectiveAccountFilter } from './rail';
import { SelectionState } from './selection.svelte';
import { SettingsSync } from './settings-sync';
import { accountProblems, combineSyncStates } from './sync-status';
import { viewSpec } from '../ui-spec';

import { groupThreadsByDay, type ViewId } from './views';

export type SurfaceKind = 'app' | 'sidepanel';
export type WorkspaceSurface = 'list' | 'focus' | 'compose' | 'settings';
export const ACCOUNT_FILTER_KEY = 'bolty.accountFilter';

function readAccountFilter(): string[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(ACCOUNT_FILTER_KEY) ?? '[]');
    return Array.isArray(ids) ? ids.filter((id): id is string => typeof id === 'string') : [];
  } catch {
    return [];
  }
}

export interface ListReturnContext {
  viewId: ViewId;
  scrollTop: number;
  selectedThreadKey: ThreadKey | null;
}

export interface ComposerSession {
  mode: ComposeMode;
  draft: Draft;
}

// ~44 rows of lead so a fast fling triggers the next-page append before the
// bottom is reached, hiding Gmail-hydration latency.
export const THREAD_LIST_PREFETCH_THRESHOLD_PX = 2000;

export class WorkspaceState {
  readonly surface: SurfaceKind;

  authLoading = $state(true);
  bannerTone = $state<'info' | 'warning' | 'error'>('info');
  syncMessage = $state('');
  search = $state('');

  accounts = $state<AccountSummary[]>([]);
  settings = $state<AppSettings>(DEFAULT_SETTINGS);
  /** False until the core's values arrive, so defaults never repaint the page. */
  settingsLoaded = $state(false);
  /** Bumped on every SettingsChanged so open editors re-read what lives outside `settings` (signatures). */
  settingsRevision = $state(0);
  /** Orders settings writes and rejects reads that predate a local edit. */
  settingsSync = new SettingsSync();
  /** The surface Settings returns to. */
  settingsReturn = $state<Exclude<WorkspaceSurface, 'settings'>>('list');
  /** Default sender for new mail: the first account in the user's order. */
  activeAccountId = $derived(defaultAccountId(this.accounts));
  /** Accounts the list is narrowed to, as chosen; empty shows every account merged. */
  accountFilter = $state<string[]>(readAccountFilter());
  /** The filter as query ids: unknown accounts drop out, and all-selected means none (merged). */
  filteredAccountIds = $derived(effectiveAccountFilter(this.accountFilter, this.accounts));
  /** Where new mail comes from: the one account on screen, else the default. */
  composeAccountId = $derived(composeAccountId(this.filteredAccountIds, this.activeAccountId));
  /** Rows ticked in the list; cleared by anything that changes which rows are on screen. */
  readonly selection = new SelectionState();
  mailboxes = $state<Mailbox[]>([]);
  activeViewId = $state<ViewId>('inbox');
  threads = $state<ThreadSummary[]>([]);
  threadCursor = $state<ThreadCursor | null>(null);
  threadHasMore = $state(true);
  // Starts true: nothing has loaded at construction, so the list renders a quiet
  // loading state instead of flashing "All clear." before the first call resolves.
  threadListLoadingInitial = $state(true);
  threadListLoadingMore = $state(false);
  threadListError = $state<string | null>(null);
  // True briefly while rows leave (optimistic removal) or return (undo), so the list animates them.
  rowsAnimating = $state(false);
  // Until this time, a reload that brings rows back animates them in. Not render state.
  rowsRestoreUntil = 0;
  accountsError = $state<string | null>(null);
  // Request guards, not render state — intentionally non-reactive.
  threadLoadToken = 0;
  threadDetailLoadToken = 0;
  // Typed in since the core last saved the composer; a failed save leaves it set.
  composerEdited = false;
  /** Adds text at the message's caret; set while its editor is on screen. */
  insertInBody: ((text: string) => void) | null = null;
  timers: Record<'draftSave' | 'search' | 'threadsReload' | 'metaReload' | 'undoSend' | 'rowsAnimate', ReturnType<typeof setTimeout> | null> = {
    draftSave: null,
    search: null,
    threadsReload: null,
    metaReload: null,
    undoSend: null,
    rowsAnimate: null,
  };

  selectedThreadKey = $state<ThreadKey | null>(null);
  threadDetail = $state<ThreadDetail | null>(null);
  drafts = $state<Draft[]>([]);
  /** New mail being written, shown at the top of the inbox. */
  syncStates = $state<SyncState[]>([]);
  composer = $state<ComposerSession | null>(null);
  snippets = $state<Snippet[]>([]);

  labelPickerOpen = $state(false);
  /** The time picker open for the draft: when to send it, or when to be reminded. */
  whenPicker = $state<'send-later' | 'remind' | 'snooze' | null>(null);

  /** Typed while a composer is on its way, for the field that takes the focus (macOS: PendingField). */
  heldKeys: string | null = null;
  undoSendDraftId = $state<string | null>(null);
  undoSendSecondsLeft = $state(0);
  undoSendAt = 0;

  accountConnectInFlight = $state(false);
  offline = $state(!(navigator.onLine ?? true));
  updateReady = $state(false);
  engineDown = $state<string | null>(null);
  commandMenuOpen = $state(false);
  commandQuery = $state('');
  workspaceSurface = $state<WorkspaceSurface>('list');
  returnContext = $state<ListReturnContext | null>(null);
  pendingThreadListRefresh = $state(false);
  threadListScroller = $state<HTMLElement | null>(null);

  // UI state.
  currentIndex = $state(0);
  openMenu = $state<MenuId | null>(null);
  helpOpen = $state(false);
  /** The files of one message shown over the app, and which one. */
  attachmentPreview = $state<{ files: Attachment[]; index: number } | null>(null);
  searchOpen = $state(false);
  // Bumped to put the cursor in the search input.
  searchFocus = $state(0);
  /** The open thread's find bar, and a bump to put the cursor in it. */
  findOpen = $state(false);
  findFocus = $state(0);

  activeMailboxId = $derived(viewSpec(this.activeViewId).mailbox);
  signedOutAccounts = $derived(this.accounts.filter((account) => account.needs_sign_in));
  // One signed-in account opens the workspace; signed-out ones get a warning on their rail tile instead of the sign-in screen.
  isAuthenticated = $derived(this.accounts.length > this.signedOutAccounts.length);
  get isCompanionSurface() {
    return this.surface === 'sidepanel';
  }

  activeMailbox = $derived(this.mailboxes.find((mailbox) => mailbox.id === this.activeMailboxId) ?? null);
  activeAccount = $derived(
    this.accounts.find((account) => account.id === this.activeAccountId) ?? this.accounts[0] ?? null,
  );
  threadPageSize = $derived(this.isCompanionSurface ? 12 : 50);
  isDarkTheme = $derived(this.settings.theme === 'dark');
  threadGroups = $derived(groupThreadsByDay(this.threads));
  orderedThreads = $derived(this.threadGroups.flatMap((group) => group.threads));
  showPrimaryDetail = $derived(Boolean(this.composer || this.threadDetail));
  syncSummary = $derived(combineSyncStates(this.syncStates));
  /** With every account signed out, the sign-in screen says so instead. */
  accountProblems = $derived(this.isAuthenticated ? accountProblems(this.syncStates, this.accounts) : []);
  /** Problems the user closed; each may show again once it has cleared (forgetSolvedProblems). */
  dismissedProblems = $state<string[]>([]);
  bootstrapProgress = $derived(this.syncSummary?.bootstrap ?? null);

  bottomSyncNotice = $derived.by(() => {
    if (this.updateReady) {
      return { tone: 'info' as const, message: 'A new version of Bolty is ready.', update: true };
    }

    if (this.offline) {
      return { tone: 'info' as const, message: 'You’re offline. Changes will sync when you’re back online.' };
    }

    if (this.bannerTone !== 'info') {
      return {
        tone: this.bannerTone,
        message: sanitizeUserFacingErrorMessage(this.syncMessage),
        dismiss: () => {
          this.bannerTone = 'info';
          this.syncMessage = '';
        },
      };
    }

    const problem = this.accountProblems.find(({ id }) => !this.dismissedProblems.includes(id));
    if (problem) {
      return {
        tone: 'error' as const,
        message: problem.message,
        signIn: problem.signIn,
        dismiss: () => {
          this.dismissedProblems = [...this.dismissedProblems, problem.id];
        },
      };
    }

    return null;
  });

  // Any account's first sync (including one just added) holds the inbox behind the
  // loading screen, so the list appears with that account's mail already in it.
  showBootstrapLoading = $derived(
    !this.isCompanionSurface &&
      this.isAuthenticated &&
      this.activeViewId === 'inbox' &&
      !this.composer &&
      !this.threadDetail &&
      Boolean(this.bootstrapProgress && this.bootstrapProgress.phase !== 'backfilling'),
  );
  /** Only the list surfaces (lists and search results) carry the account rail; the first-sync loader covers the window. */
  showsRail = $derived(this.workspaceSurface === 'list' && !this.showBootstrapLoading);
  /** The open email, the new message and Settings put their own title where the top bar would be, like Superhuman. */
  showsTopBar = $derived(this.showsRail);

  constructor(surface: SurfaceKind) {
    this.surface = surface;
  }

  /** Animates the next row insertions/removals; outlasts ListView's 200ms slide. */
  animateRows() {
    this.rowsAnimating = true;
    if (this.timers.rowsAnimate) clearTimeout(this.timers.rowsAnimate);
    this.timers.rowsAnimate = setTimeout(() => {
      this.rowsAnimating = false;
      this.timers.rowsAnimate = null;
    }, 250);
  }

  forgetSolvedProblems() {
    this.dismissedProblems = this.dismissedProblems.filter((id) => this.accountProblems.some((problem) => problem.id === id));
  }

  /** Undo restores rows through the store-change reload, which lands shortly after. */
  expectRestoredRows() {
    this.rowsRestoreUntil = performance.now() + 2000;
  }
}

const WORKSPACE_CONTEXT_KEY = Symbol('bolty.workspace');

export function createWorkspaceState(surface: SurfaceKind): WorkspaceState {
  return new WorkspaceState(surface);
}

export function setWorkspaceContext(ws: WorkspaceState): WorkspaceState {
  setContext(WORKSPACE_CONTEXT_KEY, ws);
  return ws;
}

export function getWorkspaceContext(): WorkspaceState {
  const ws = getContext<WorkspaceState | undefined>(WORKSPACE_CONTEXT_KEY);
  if (!ws) {
    throw new Error('Workspace context missing. Call setWorkspaceContext in a root component first.');
  }

  return ws;
}
