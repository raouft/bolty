// Runs the shared `Command`s (bolty_model::ui) from keys, the palette and the bulk bar,
// mirroring the macOS AppModel so both apps behave the same.
import { core, type Command, type ComposeMode, type LabelRef, type Mailbox, type SnoozeKind, type ThreadAction, type ThreadSummary } from '../core';
import { commandForKey, gmailThreadUrl, leavesView, SEQUENCE_KEYS, UI_SPEC, viewLabel } from '../ui-spec';

import { applyThreadAction, closeComposer, closeSettings, compose, composePasted, discardComposer, openSettings, openThreadAt, removeThreads, sendCurrentDraft, showActionResult, undoSend } from './actions';
import { createMessageCopier, hasTextSelection, selectEmailText } from './copy-message';
import { sanitizeUserFacingErrorMessage } from './errors';
import { connectAccount, loadThread, loadThreads, logoutActiveAccount, openThread, setAccountFilter } from './loaders';
import { railFilterForSlot } from './rail';
import { parseThreadKey, threadKey, type ThreadKey } from './model';
import type { SelectionState } from './selection.svelte';
import type { WorkspaceState } from './state.svelte';
import { getToastState } from './toast.svelte';
import type { UndoState } from './undo.svelte';
import { senderKey, type ViewId } from './views';

export interface ShortcutDeps {
  ws: WorkspaceState;
  selection: SelectionState;
  undo: UndoState;
  /** View switching owns loadThreads/counters; provided by the shell. */
  goView: (view: ViewId) => void;
  /** Host-owned back navigation can keep browser history in sync. */
  backToList: () => void | Promise<void>;
  toggleTheme: () => void;
  toggleAvatars: () => void;
  toggleAutocomplete: () => void;
}

const SEQUENCE_MS = 900;

const LIST_SELECTION: ReadonlySet<Command> = new Set<Command>([
  'InvertSelection', 'ExtendDown', 'ExtendUp', 'ToggleSelect', 'SelectRange', 'SelectSameSender',
]);

/**
 * Enter/Space on a focused button or link activate it; they mustn't also run a shortcut.
 * List rows (tabindex=-1) stay on the list's keyboard path.
 */
function isActivationKey(ev: KeyboardEvent): boolean {
  if (ev.key !== 'Enter' && ev.key !== ' ') return false;
  return (
    ev.target instanceof HTMLElement &&
    ev.target.closest('button, a[href], summary, [role="button"]:not([tabindex="-1"])') !== null
  );
}

function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }

  const tag = target.tagName.toLowerCase();
  return tag === 'input' || tag === 'textarea' || tag === 'select' || target.isContentEditable;
}

export function createShortcutController({
  ws,
  selection,
  undo,
  goView,
  backToList,
  toggleTheme,
  toggleAvatars,
  toggleAutocomplete,
}: ShortcutDeps) {
  const toast = getToastState();
  /** First key of a sequence, waiting for the second. */
  let armed: string | null = null;
  let armTimer: ReturnType<typeof setTimeout> | null = null;

  const arm = (key: string) => {
    armed = key;
    if (armTimer) clearTimeout(armTimer);
    armTimer = setTimeout(() => {
      armed = null;
      armTimer = null;
    }, SEQUENCE_MS);
  };

  /**
   * Actions hit the open thread in the reader, else the selection, else the cursor row.
   * Draft rows aren't threads: they can only be trashed, so other actions pass them by.
   */
  const targetKeys = (drafts = false): ThreadKey[] => {
    if (ws.workspaceSurface === 'focus' && ws.selectedThreadKey) {
      return [ws.selectedThreadKey];
    }
    if (selection.count > 0) {
      const passed = new Set(drafts ? [] : ws.orderedThreads.filter((thread) => thread.draft_id).map(threadKey));
      return [...selection.keys].filter((key) => !passed.has(key));
    }
    const current = ws.orderedThreads[ws.currentIndex];
    return current && (drafts || !current.draft_id) ? [threadKey(current)] : [];
  };

  const targetThreads = (): ThreadSummary[] => {
    const byKey = new Set(targetKeys());
    // The open thread is often also a list row; keep one copy.
    const rows = new Map<ThreadKey, ThreadSummary>();
    for (const thread of [...ws.orderedThreads, ...(ws.threadDetail ? [ws.threadDetail.thread] : [])]) {
      const key = threadKey(thread);
      if (byKey.has(key) && !rows.has(key)) rows.set(key, thread);
    }
    return [...rows.values()];
  };

  /** Bulk-bar actions show "⌘Z to undo"; everything else an Undo button. */
  const showUndoable = (message: string, commandZ = false) =>
    toast.show({
      message,
      undoable: true,
      action: commandZ ? undefined : { label: 'Undo', run: () => void runUndo() },
    });

  // The restored rows are the confirmation; the action's toast goes with them.
  const runUndo = async () => {
    toast.dismiss();
    await undo.undoLast();
  };

  // Draft rows open the composer, not the reader, so the reader steps past them.
  const readerStep = (from: number, direction: 1 | -1): number | null => {
    let index = from + direction;
    while (ws.orderedThreads[index]?.draft_id) index += direction;
    return ws.orderedThreads[index] ? index : null;
  };

  /** The open thread is leaving this view, so the reader moves to the next one (or back to the list); undo brings it back. */
  const leaveFocusForRemoval = async (): Promise<ThreadKey | null> => {
    if (ws.workspaceSurface !== 'focus' || !ws.selectedThreadKey) return null;
    const key = ws.selectedThreadKey;
    const index = ws.orderedThreads.findIndex((thread) => threadKey(thread) === key);
    const next = index < 0 ? -1 : (readerStep(index, 1) ?? readerStep(index, -1) ?? -1);
    const neighbour = ws.orderedThreads[next];
    if (!neighbour) {
      await backToList();
      return key;
    }
    ws.currentIndex = next > index ? next - 1 : next;
    ws.selectedThreadKey = threadKey(neighbour);
    void loadThread(ws, threadKey(neighbour));
    return key;
  };

  /** Applies the action first; undo and the toast only appear once it succeeded. */
  const mutate = async (
    keys: ThreadKey[],
    action: ThreadAction,
    inverse: ThreadAction,
    label: string,
    options: { commandZ?: boolean } = {},
  ): Promise<boolean> => {
    const reopen = leavesView(action, ws.activeViewId) ? await leaveFocusForRemoval() : null;
    if (!(await applyThreadAction(ws, keys, action))) {
      if (reopen) await openThread(ws, reopen);
      return false;
    }
    undo.push({
      label,
      at: Date.now(),
      undo: async () => {
        if (!(await applyThreadAction(ws, keys, inverse))) return;
        if (reopen) await openThread(ws, reopen);
      },
    });
    showUndoable(keys.length > 1 ? `${label} · ${keys.length} conversations` : label, options.commandZ);
    if (ws.workspaceSurface !== 'focus') selection.clear();
    return true;
  };

  const act = async (command: 'Archive' | 'Star' | 'Trash' | 'MarkRead' | 'MarkUnread', commandZ = false) => {
    const keys = targetKeys(command === 'Trash');
    if (keys.length === 0) return;
    switch (command) {
      case 'Archive':
        return mutate(keys, 'Archive', 'MoveToInbox', 'Archived', { commandZ });
      case 'Star': {
        const rows = targetThreads();
        const starred = !(rows.length > 0 && rows.every((thread) => thread.starred));
        return mutate(keys, starred ? 'Star' : 'Unstar', starred ? 'Unstar' : 'Star', starred ? 'Starred' : 'Unstarred', { commandZ });
      }
      case 'Trash':
        return ws.activeViewId === 'trash'
          ? mutate(keys, 'Restore', 'Trash', 'Restored to Inbox', { commandZ })
          : mutate(keys, 'Trash', 'Restore', 'Moved to Trash', { commandZ });
      case 'MarkRead':
        return mutate(keys, 'MarkRead', 'MarkUnread', 'Marked read', { commandZ });
      case 'MarkUnread':
        if ((await mutate(keys, 'MarkUnread', 'MarkRead', 'Marked unread', { commandZ })) && ws.workspaceSurface === 'focus') {
          await backToList();
        }
    }
  };

  const snooze = async (wakeAt: number, kind: SnoozeKind) => {
    const keys = targetKeys();
    if (keys.length === 0) return;
    selection.clear();
    const reopen = await leaveFocusForRemoval();
    removeThreads(ws, keys);
    const label = kind === 'snooze' ? 'Snoozed' : 'Follow-up set';
    try {
      for (const key of keys) {
        const { accountId, id } = parseThreadKey(key);
        await core.snooze(accountId, id, wakeAt, kind);
      }
    } catch (error) {
      toast.show({
        message: `Couldn’t snooze: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`,
        undoable: false,
      });
      await loadThreads(ws).catch(() => undefined);
      if (reopen) await openThread(ws, reopen);
      return;
    }
    undo.push({
      label,
      at: Date.now(),
      undo: async () => {
        for (const key of keys) {
          const { accountId, id } = parseThreadKey(key);
          await core.unsnooze(accountId, id);
        }
        await showActionResult(ws);
        if (reopen) await openThread(ws, reopen);
      },
    });
    showUndoable(label);
  };

  /** Adds the label to the targets, or removes it when they all have it. Each account has its own id for the label. */
  const toggleLabel = async (label: Pick<Mailbox, 'name' | 'label_refs'>, adding = false) => {
    ws.labelPickerOpen = false;
    const idFor = (thread: ThreadSummary) => label.label_refs.find((ref) => ref.account_id === thread.account_id)?.label_id;
    const rows = targetThreads().filter((thread) => idFor(thread) !== undefined);
    if (rows.length === 0) return;
    const has = (thread: ThreadSummary) => thread.label_ids.includes(idFor(thread)!);
    const removing = !adding && rows.every(has);
    const byLabelId = new Map<string, ThreadKey[]>();
    for (const thread of removing ? rows : rows.filter((thread) => !has(thread))) {
      const id = idFor(thread)!;
      byLabelId.set(id, [...(byLabelId.get(id) ?? []), threadKey(thread)]);
    }
    const apply = async (add: boolean) =>
      (
        await Promise.all(
          [...byLabelId].map(([id, keys]) =>
            applyThreadAction(ws, keys, add ? { AddLabels: { label_ids: [id] } } : { RemoveLabels: { label_ids: [id] } }),
          ),
        )
      ).every(Boolean);
    if (!(await apply(!removing))) return;
    const message = `${removing ? 'Removed' : 'Added'} “${label.name}”`;
    undo.push({ label: message, at: Date.now(), undo: async () => void (await apply(removing)) });
    showUndoable(rows.length > 1 ? `${message} · ${rows.length} conversations` : message);
    if (ws.workspaceSurface !== 'focus') selection.clear();
  };

  /** Creates the label on each target's account, then adds it to the targets. */
  const createLabel = async (name: string) => {
    ws.labelPickerOpen = false;
    const accountIds = [...new Set(targetThreads().map((thread) => thread.account_id))];
    if (accountIds.length === 0) return;
    let refs: LabelRef[];
    try {
      const labels = await Promise.all(accountIds.map((accountId) => core.createLabel(accountId, name)));
      refs = labels.map((label) => ({ account_id: label.account_id, label_id: label.id }));
      name = labels[0]!.name;
    } catch (error) {
      toast.show({
        message: `Couldn’t create label: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`,
        undoable: false,
      });
      return;
    }
    await toggleLabel({ name, label_refs: refs }, true);
  };

  const copier = createMessageCopier({ pasteHint: true });

  /** The open thread, else the cursor row. */
  /** The open thread, else the cursor row. */
  const currentThread = () =>
    ws.workspaceSurface === 'focus' ? ws.threadDetail?.thread : ws.orderedThreads[ws.currentIndex];

  const copyMessage = async () => {
    const thread = currentThread();
    if (thread) await copier.copy(thread);
  };

  const openInGmail = () => {
    const thread = currentThread();
    const account = ws.accounts.find((a) => a.id === thread?.account_id);
    if (!thread || thread.draft_id || !account) return;
    window.open(gmailThreadUrl(account.email, thread.id), '_blank', 'noopener');
  };

  /** Pasting outside a text field starts new mail; Bolty's own copy brings its subject. */
  const handlePaste = (ev: ClipboardEvent) => {
    if (!ws.isAuthenticated || ws.composer || ws.workspaceSurface === 'settings') return;
    if (ws.commandMenuOpen || ws.labelPickerOpen || ws.whenPicker) return;
    if (isTypingTarget(ev.target)) return;
    const text = ev.clipboardData?.getData('text/plain').trim();
    if (!text) return;
    ev.preventDefault();
    const mail = copier.lastMail;
    const ours = mail?.text.trim() === text;
    void composePasted(ws, ours ? mail!.subject : '', ours ? mail!.draft_text : text);
  };

  /** Keeps what's typed before the composer is up: it's the start of the message, not shortcuts. */
  const openingComposer = async (open: () => Promise<void>) => {
    // One already open may stay, and only a new one takes the held keys.
    if (ws.composer) return open();
    ws.heldKeys = '';
    try {
      await open();
    } finally {
      if (!ws.composer) ws.heldKeys = null;
    }
  };

  const holdKey = (ev: KeyboardEvent, held: string) => {
    if (ev.metaKey || ev.ctrlKey || ev.altKey) return;
    if (ev.key.length === 1) ws.heldKeys = held + ev.key;
    else if (ev.key === 'Enter') ws.heldKeys = `${held}\n`;
    else if (ev.key === 'Backspace') ws.heldKeys = held.slice(0, -1);
    else return;
    ev.preventDefault();
  };

  const startReply = async (mode: ComposeMode) => {
    if (ws.workspaceSurface !== 'focus' && !ws.orderedThreads[ws.currentIndex]) return;
    await openingComposer(async () => {
      if (ws.workspaceSurface !== 'focus') await openThreadAt(ws, ws.currentIndex);
      await compose(ws, mode);
    });
  };

  const move = (direction: 1 | -1) => {
    if (ws.workspaceSurface === 'focus') {
      const nextIndex = readerStep(ws.currentIndex, direction);
      const target = nextIndex === null ? undefined : ws.orderedThreads[nextIndex];
      if (nextIndex !== null && target && threadKey(target) !== ws.selectedThreadKey) {
        ws.currentIndex = nextIndex;
        ws.selectedThreadKey = threadKey(target);
        void loadThread(ws, threadKey(target));
      }
      return;
    }
    ws.currentIndex = Math.max(0, Math.min(ws.orderedThreads.length - 1, ws.currentIndex + direction));
  };

  const run = async (command: Command) => {
    if (typeof command !== 'string') {
      if ('GoTo' in command) {
        const view = command.GoTo.view;
        goView(view);
        toast.show({
          message: viewLabel(view),
          undoable: false,
        });
      } else if ('ShowAccounts' in command) {
        const ids = railFilterForSlot(command.ShowAccounts.slot, ws.accounts);
        if (ids) await setAccountFilter(ws, ids);
      }
      return;
    }

    // An open thread covers the list, so nothing in the list gets selected from there.
    if (ws.workspaceSurface === 'focus') {
      if (command === 'SelectAll') return selectEmailText();
      if (LIST_SELECTION.has(command)) return;
    }

    switch (command) {
      case 'OpenPalette':
        ws.commandMenuOpen = true;
        return;
      case 'OpenSearch':
        ws.openMenu = null;
        ws.searchOpen = true;
        ws.searchFocus += 1;
        return;
      case 'OpenHelp':
        ws.helpOpen = true;
        return;
      case 'OpenSettings':
        openSettings(ws);
        return;
      case 'Undo':
        // A send still in its undo window is the last action, unless something was done since.
        if (ws.undoSendDraftId && ws.undoSendAt >= (undo.entries.at(-1)?.at ?? 0)) return undoSend(ws);
        return runUndo();
      case 'SelectAll':
        selection.selectAll(ws.orderedThreads);
        return;
      case 'InvertSelection':
        selection.invert(ws.orderedThreads);
        return;
      case 'Open':
        if (ws.workspaceSurface === 'focus') return startReply('Reply');
        else if (ws.orderedThreads[ws.currentIndex]) await openThreadAt(ws, ws.currentIndex);
        return;
      case 'Down':
        return move(1);
      case 'Up':
        return move(-1);
      case 'Top':
        ws.currentIndex = 0;
        return;
      case 'Bottom':
        ws.currentIndex = Math.max(0, ws.orderedThreads.length - 1);
        return;
      case 'ExtendDown':
      case 'ExtendUp':
        ws.currentIndex = selection.extendKeyboard(command === 'ExtendDown' ? 1 : -1, ws.currentIndex, ws.orderedThreads);
        return;
      case 'ToggleSelect': {
        const current = ws.orderedThreads[ws.currentIndex];
        if (current) selection.toggle(threadKey(current), ws.currentIndex);
        return;
      }
      case 'SelectRange':
        if (selection.lastAnchor != null) selection.selectRange(selection.lastAnchor, ws.currentIndex, ws.orderedThreads);
        return;
      case 'SelectSameSender': {
        const current = ws.orderedThreads[ws.currentIndex];
        if (current) selection.selectSameSender(senderKey(current), ws.orderedThreads, senderKey);
        return;
      }
      case 'Archive':
      case 'Star':
      case 'Trash':
      case 'MarkRead':
      case 'MarkUnread':
        return act(command);
      case 'Snooze':
        if (targetKeys().length > 0) ws.whenPicker = 'snooze';
        return;
      case 'Label':
        if (targetKeys().length > 0) ws.labelPickerOpen = true;
        return;
      case 'Reply':
        return startReply('Reply');
      case 'ReplyAll':
        return startReply('ReplyAll');
      case 'Forward':
        return startReply('Forward');
      case 'CopyMessage':
        return copyMessage();
      case 'OpenInGmail':
        return openInGmail();
      case 'FindInThread':
        if (ws.workspaceSurface !== 'focus') return run('OpenSearch');
        ws.findOpen = true;
        ws.findFocus += 1;
        return;
      case 'Compose':
        return openingComposer(() => compose(ws, 'New'));
      case 'ToggleTheme':
        return toggleTheme();
      case 'ToggleAvatars':
        return toggleAvatars();
      case 'ToggleAutocomplete':
        return toggleAutocomplete();
      case 'ConnectAccount':
        return connectAccount(ws);
      case 'SignOut':
        return logoutActiveAccount(ws);
    }
  };

  const handleKeydown = (ev: KeyboardEvent) => {
    if (!ws.isAuthenticated) return;
    const key = ev.key;
    const meta = ev.metaKey || ev.ctrlKey;

    // Bare modifier keydowns (Shift for #/!) fire before the real key and must not consume a pending g.
    if (key === 'Shift' || key === 'Control' || key === 'Alt' || key === 'Meta') return;

    if (ws.heldKeys !== null) return holdKey(ev, ws.heldKeys);

    // An open file keeps every key, so Esc closes it and not the thread.
    if (ws.attachmentPreview) {
      const { files, index } = ws.attachmentPreview;
      const to = key === 'ArrowLeft' ? index - 1 : key === 'ArrowRight' ? index + 1 : index;
      if (key === 'Escape') {
        ev.preventDefault();
        ws.attachmentPreview = null;
      } else if (to !== index && files[to] && !(ev.target instanceof HTMLMediaElement)) {
        ev.preventDefault();
        ws.attachmentPreview = { files, index: to };
      }
      return;
    }

    // ⌘K works everywhere, including inside text fields and the palette.
    if (meta && key.toLowerCase() === 'k') {
      ev.preventDefault();
      ws.commandMenuOpen = !ws.commandMenuOpen;
      return;
    }

    // The palette and modal dialogs own their keys.
    if (ws.commandMenuOpen || ws.labelPickerOpen || ws.whenPicker) {
      return;
    }

    // Settings keeps only ⌘K, ? and Esc; its fields own every other key.
    if (ws.workspaceSurface === 'settings') {
      if (key === 'Escape') {
        ev.preventDefault();
        if (ws.helpOpen) ws.helpOpen = false;
        else if (ws.openMenu) ws.openMenu = null;
        else if (isTypingTarget(ev.target)) (ev.target as HTMLElement).blur();
        else void closeSettings(ws);
      } else if (key === '?' && !isTypingTarget(ev.target) && !isActivationKey(ev)) {
        ev.preventDefault();
        ws.helpOpen = !ws.helpOpen;
      }
      return;
    }

    // ⌘, opens Settings from anywhere, including text fields and an open composer.
    if (commandForKey(ev, null) === 'OpenSettings') {
      ev.preventDefault();
      openSettings(ws);
      return;
    }

    // The find bar works over a reply too, and its field keeps its own keys (FindBar.svelte).
    if (ws.workspaceSurface === 'focus') {
      if (ws.findOpen && key === 'Escape' && !ws.helpOpen && !ws.openMenu) {
        ev.preventDefault();
        ws.findOpen = false;
        return;
      }
      if (commandForKey(ev, null) === 'FindInThread') {
        ev.preventDefault();
        void run('FindInThread');
        return;
      }
      if (ws.findOpen && (ev.target as Element).closest?.('[data-find-bar]')) return;
    }

    // Inline replies keep the reader's surface, so key off the open draft rather than the surface.
    if (ws.composer) {
      // A recipient suggestion list already handled its keys (RecipientInput.svelte).
      if (ev.defaultPrevented) return;
      if (key === 'Escape' && ws.openMenu) {
        // The send menu closes first, not the draft.
        ev.preventDefault();
        ws.openMenu = null;
      } else if (key === 'Escape') {
        ev.preventDefault();
        // From a reply, straight to the list, as from any thread; its × closes only the reply.
        const inReader = ws.workspaceSurface === 'focus';
        void closeComposer(ws).then(() => (inReader ? backToList() : undefined));
      } else if (meta && key === 'Enter') {
        ev.preventDefault();
        void sendCurrentDraft(ws);
      } else if (meta && ev.shiftKey && (key === ',' || key === '<')) {
        ev.preventDefault();
        void discardComposer(ws);
      }
      return;
    }

    if (isTypingTarget(ev.target) || isActivationKey(ev)) return;

    if (key === 'Escape') {
      if (ws.helpOpen) ws.helpOpen = false;
      else if (ws.openMenu) ws.openMenu = null;
      else if (ws.workspaceSurface === 'focus') void backToList();
      else if (selection.count > 0) selection.clear();
      else if (ws.search) goView('inbox');
      else if (ws.searchOpen) ws.searchOpen = false;
      return;
    }

    if (ws.helpOpen) {
      if (key === '?') ws.helpOpen = false;
      return;
    }

    const after = armed;
    armed = null;
    const command = (after && commandForKey(ev, after)) || commandForKey(ev, null);
    if (!command) {
      if (SEQUENCE_KEYS.has(key) && !meta && !ev.altKey) arm(key);
      return;
    }
    if (command === 'CopyMessage' && hasTextSelection()) return;
    ev.preventDefault();
    void run(command);
  };

  /** Bulk bar: same actions, "⌘Z to undo" affordance. */
  const runBulk = (command: 'Archive' | 'MarkRead' | 'MarkUnread' | 'Trash' | 'Star') => act(command, true);

  return { handleKeydown, handlePaste, run, runBulk, snooze, toggleLabel, createLabel, runUndo };
}
