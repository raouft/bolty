
import { core, type Attachment, type ComposeMode, type Draft, type Snippet, type ThreadAction } from '../core';
import { undoSendMs } from '../settings';

import {
  applySyncError,
  captureReturnContext,
  loadMailboxes,
  loadSnippets,
  loadThreads,
  openThread,
  reloadOpenThread,
  restoreListContext,
  settleComposer,
} from './loaders';
import { sanitizeUserFacingErrorMessage } from './errors';
import { parseThreadKey, threadKey, type ThreadKey } from './model';
import { type ComposerSession, type WorkspaceState } from './state.svelte';
import { getToastState } from './toast.svelte';
import { leavesView } from '../ui-spec';
import { formatDateTime } from './views';

/** Gmail takes 25 MB per message once encoded, which files grow by over a third for. */
export const MAX_ATTACHMENT_BYTES = 18 * 1024 * 1024;

const FLAG_PATCH: Partial<Record<string, { unread?: boolean; starred?: boolean }>> = {
  MarkRead: { unread: false },
  MarkUnread: { unread: true },
  Star: { starred: true },
  Unstar: { starred: false },
};

function groupByAccount(keys: ThreadKey[]) {
  const groups = new Map<string, string[]>();
  for (const key of keys) {
    const { accountId, id } = parseThreadKey(key);
    groups.set(accountId, [...(groups.get(accountId) ?? []), id]);
  }
  return groups;
}

/** Drops rows optimistically and keeps the list cursor on a row. */
export function removeThreads(ws: WorkspaceState, keys: ThreadKey[]) {
  const removed = new Set<string>(keys);
  ws.animateRows();
  ws.threads = ws.threads.filter((thread) => !removed.has(threadKey(thread)));
  ws.currentIndex = Math.min(ws.currentIndex, Math.max(0, ws.orderedThreads.length - 1));
}

/**
 * Applies a thread action across accounts. The engine writes locally before resolving and syncs Gmail after.
 * On failure the optimistic change is rolled back and an error toast shown; resolves false.
 */
export async function applyThreadAction(ws: WorkspaceState, keys: ThreadKey[], action: ThreadAction): Promise<boolean> {
  if (keys.length === 0) {
    return true;
  }

  // Optimistic: the engine's change event reloads real state a moment later.
  const selected = new Set<string>(keys);
  const patch = typeof action === 'string' ? FLAG_PATCH[action] : undefined;
  if (patch) {
    ws.threads = ws.threads.map((thread) => (selected.has(threadKey(thread)) ? { ...thread, ...patch } : thread));
    if (ws.threadDetail && selected.has(threadKey(ws.threadDetail.thread))) {
      Object.assign(ws.threadDetail.thread, patch);
    }
  }
  const leaves = leavesView(action, ws.activeViewId);
  if (leaves) {
    removeThreads(ws, keys);
  }

  try {
    await Promise.all(
      [...groupByAccount(keys)].map(([accountId, threadIds]) => core.perform(accountId, threadIds, action)),
    );
    if (!patch && !leaves) await showActionResult(ws);
    return true;
  } catch (error) {
    getToastState().show({ message: `Couldn’t apply: ${errorMessage(error)}`, undoable: false });
    await Promise.all([loadThreads(ws), reloadOpenThread(ws)]).catch(() => undefined);
    return false;
  }
}

/** The change event's reload waits while the list is scrolled; rows the user brings back or labels show now. */
export async function showActionResult(ws: WorkspaceState) {
  if (ws.activeViewId !== 'drafts') await loadThreads(ws);
}

function errorMessage(error: unknown) {
  return sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error));
}

function showNotice(message: string) {
  getToastState().show({ message, undoable: false }, 4000);
}

// ---- compose ----

export async function compose(ws: WorkspaceState, mode: ComposeMode) {
  if (ws.workspaceSurface === 'list') {
    ws.returnContext = captureReturnContext(ws);
  }

  if (mode === 'New') {
    // The composer's From picker can change it.
    if (!ws.composeAccountId) {
      return;
    }
    await presentComposer(ws, { mode, draft: await core.compose(ws.composeAccountId, mode, undefined) });
    return;
  }

  if (!ws.selectedThreadKey) {
    return;
  }

  // Replies and forwards always come from the account that received the thread.
  const { accountId, id } = parseThreadKey(ws.selectedThreadKey);
  await presentComposer(ws, { mode, draft: await core.compose(accountId, mode, id) });
}

/** New mail holding what was pasted outside a text field. */
export async function composePasted(ws: WorkspaceState, subject: string, text: string) {
  if (!ws.composeAccountId) {
    return;
  }
  if (ws.workspaceSurface === 'list') {
    ws.returnContext = captureReturnContext(ws);
  }
  await presentComposer(ws, { mode: 'New', draft: await core.composePasted(ws.composeAccountId, subject, text) });
}

/** New mail from a `mailto:` link in an email, from the account reading it. */
export async function composeMailto(ws: WorkspaceState, url: string) {
  const accountId = ws.threadDetail?.thread.account_id ?? ws.composeAccountId;
  if (!accountId) return;
  try {
    await presentComposer(ws, { mode: 'New', draft: await core.composeMailto(accountId, url) });
  } catch {
    // An older extension can't; the system's mail app still can.
    window.open(url);
  }
}

/** Replies and forwards open under their thread in the reader; new mail gets its own page. */
async function presentComposer(ws: WorkspaceState, session: ComposerSession) {
  // The draft already open keeps its unsaved edits; a different one is put away first.
  if (ws.composer?.draft.id === session.draft.id) {
    session = { ...session, draft: { ...ws.composer.draft, to: session.draft.to, cc: session.draft.cc } };
  } else if (ws.composer) {
    settleComposer(ws);
  }
  const { account_id, thread_id } = session.draft;
  if (thread_id) {
    const key = threadKey({ account_id, id: thread_id });
    if (ws.selectedThreadKey !== key || !ws.threadDetail) {
      await openThread(ws, key);
    }
    if (ws.threadDetail?.thread.id === thread_id) {
      ws.composer = session;
      ws.workspaceSurface = 'focus';
      return;
    }
  }
  ws.composer = session;
  ws.workspaceSurface = 'compose';
}

export function updateComposerDraft(ws: WorkspaceState, patch: Partial<Draft>) {
  if (!ws.composer) {
    return;
  }

  ws.composer = { ...ws.composer, draft: { ...ws.composer.draft, ...patch } };
  scheduleDraftSave(ws);
}

function clearDraftSaveTimer(ws: WorkspaceState) {
  if (ws.timers.draftSave) {
    clearTimeout(ws.timers.draftSave);
    ws.timers.draftSave = null;
  }
}

export function scheduleDraftSave(ws: WorkspaceState) {
  clearDraftSaveTimer(ws);
  ws.composerEdited = true;
  ws.timers.draftSave = setTimeout(() => {
    ws.timers.draftSave = null;
    void saveComposerDraft(ws).catch((error) => showNotice(`Couldn’t save draft: ${errorMessage(error)}`));
  }, 600);
}

/** The newest save still in the core, which would bring back a draft deleted or sent before it lands. */
let saving: Promise<unknown> = Promise.resolve();

async function saveComposerDraft(ws: WorkspaceState): Promise<Draft | null> {
  const composer = ws.composer;
  if (!composer) {
    return null;
  }
  ws.composerEdited = false;
  let saved: Draft;
  try {
    const save = core.saveDraft(composer.draft);
    saving = save.catch(() => undefined);
    saved = await save;
  } catch (error) {
    ws.composerEdited = true;
    throw error;
  }
  if (ws.composer?.draft.id === saved.id) {
    // Keep edits typed while the save was in flight.
    ws.composer = { ...ws.composer, draft: { ...ws.composer.draft, updated_at: saved.updated_at, status: saved.status } };
  }
  return saved;
}

/** New mail can move between accounts; replies stay on the thread's account. */
export function changeComposerFrom(ws: WorkspaceState, accountId: string) {
  const composer = ws.composer;
  if (!composer || composer.draft.thread_id || composer.draft.account_id === accountId) {
    return;
  }

  updateComposerDraft(ws, { account_id: accountId });
}

export async function sendCurrentDraft(ws: WorkspaceState, options: { sendAt?: number } = {}) {
  const draftId = ws.composer?.draft.id;
  if (!draftId) {
    return;
  }

  while (attaching.has(draftId)) {
    showNotice('Sending once your files are attached…');
    const failed = await attaching.get(draftId)!;
    if (failed.length > 0) {
      if (ws.composer?.draft.id === draftId) showNotice(`Not sent: ${fileNames(failed)} couldn’t be attached`);
      return;
    }
  }
  const composer = ws.composer;
  // Closed, discarded or already sent while the files were read.
  if (composer?.draft.id !== draftId) {
    return;
  }

  clearDraftSaveTimer(ws);

  const delay = options.sendAt ? Math.max(0, options.sendAt - Date.now()) : undoSendMs(ws.settings.undo_send);
  await leaveComposer(ws);
  try {
    await saving;
    const scheduled = await core.sendDraft(composer.draft, delay);
    // Shows it in its thread now rather than after the change event's pause.
    if (composer.draft.thread_id) void reloadOpenThread(ws).catch(() => undefined);
    if (options.sendAt) {
      getToastState().show({ message: `Send scheduled for ${formatDateTime(options.sendAt)}`, undoable: false });
    } else {
      startUndoCountdown(ws, scheduled.id, delay);
    }
  } catch (error) {
    getToastState().show({ message: `Couldn’t send: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`, undoable: false });
    await presentComposer(ws, composer);
  }
}

export async function scheduleSendAt(ws: WorkspaceState, sendAt: number) {
  ws.whenPicker = null;
  await sendCurrentDraft(ws, { sendAt });
}

export function clearUndoSendTimer(ws: WorkspaceState) {
  if (ws.timers.undoSend) {
    clearInterval(ws.timers.undoSend);
    ws.timers.undoSend = null;
  }
}

export function startUndoCountdown(ws: WorkspaceState, draftId: string, delayMs: number) {
  clearUndoSendTimer(ws);
  ws.undoSendDraftId = draftId;
  ws.undoSendSecondsLeft = Math.ceil(delayMs / 1000);
  ws.undoSendAt = Date.now();
  ws.timers.undoSend = setInterval(() => {
    ws.undoSendSecondsLeft -= 1;
    if (ws.undoSendSecondsLeft <= 0) {
      clearUndoSendTimer(ws);
      ws.undoSendDraftId = null;
    }
  }, 1000);
}

export async function undoSend(ws: WorkspaceState) {
  const draftId = ws.undoSendDraftId;
  if (!draftId) {
    return;
  }

  clearUndoSendTimer(ws);
  ws.undoSendDraftId = null;
  try {
    const draft = await core.cancelSend(draftId);
    if (!draft) {
      showNotice('Already sent');
      return;
    }
    // Takes the reply out of its thread as it goes back to the composer.
    if (draft.thread_id) await reloadOpenThread(ws).catch(() => undefined);
    await presentComposer(ws, { mode: draft.thread_id ? 'Reply' : 'New', draft });
  } catch (error) {
    showNotice(errorMessage(error));
  }
}

/** Opens the list row at `index`: a thread in the reader, or a draft row in the composer. */
export async function openThreadAt(ws: WorkspaceState, index: number) {
  const thread = ws.orderedThreads[index];
  if (!thread) return;
  if (thread.draft_id) {
    ws.currentIndex = index;
    const draft = await core.draft(thread.draft_id);
    if (draft) await openDraft(ws, draft);
    return;
  }
  await openThread(ws, threadKey(thread));
}

export async function openDraft(ws: WorkspaceState, draft: Draft) {
  if (ws.workspaceSurface === 'list') {
    ws.returnContext = captureReturnContext(ws);
  }

  await presentComposer(ws, { mode: draft.thread_id ? 'Reply' : 'New', draft });
}

/** Returns to where compose started: the reader if a thread is open, else the list. */
async function leaveComposer(ws: WorkspaceState) {
  ws.composer = null;
  if (ws.threadDetail) {
    ws.workspaceSurface = 'focus';
  } else {
    await closePrimaryDetail(ws);
    ws.workspaceSurface = 'list';
  }
}

/** The draft stays in the inbox or on its thread if anything's written. */
export async function closeComposer(ws: WorkspaceState) {
  settleComposer(ws);
  await leaveComposer(ws);
}

/** The rail's Bolty mark: back to the list, keeping any draft rather than leaving it live behind the list. */
export async function goHome(ws: WorkspaceState) {
  ws.openMenu = null;
  if (ws.workspaceSurface === 'settings') await closeSettings(ws);
  if (ws.composer) await closeComposer(ws);
  await closePrimaryDetail(ws);
  ws.workspaceSurface = 'list';
}

export async function discardComposer(ws: WorkspaceState) {
  clearDraftSaveTimer(ws);
  const draft = ws.composer?.draft;
  if (draft) attaching.delete(draft.id);
  try {
    await leaveComposer(ws);
    if (draft) {
      await saving;
      await core.deleteDraft(draft.id);
    }
  } catch (error) {
    showNotice(`Couldn’t discard draft: ${errorMessage(error)}`);
  }
}

// ---- snippets ----

export async function insertSnippet(ws: WorkspaceState, snippet: Snippet) {
  if (!ws.composer) {
    return;
  }

  const draft = ws.composer.draft;
  const [first] = await core.splitRecipients(draft.to.join(','));
  const parts = await core.recipientParts(first ?? '');
  const rendered = await core.renderSnippet(snippet.body, {
    first_name: parts.first_name,
    full_name: parts.full_name,
    email: parts.email,
    subject: draft.subject,
  });
  const current = ws.composer?.draft;
  if (current?.id !== draft.id) {
    return;
  }
  if (ws.insertInBody) return ws.insertInBody(rendered);
  const added = current.body_text || current.body_html ? `\n${rendered}` : rendered;
  updateComposerDraft(ws, {
    body_text: current.body_text ? `${current.body_text}\n${added}` : added,
    body_html: (current.body_html || toHtml(current.body_text)) + toHtml(added),
  });
}

export function openSettings(ws: WorkspaceState) {
  if (ws.workspaceSurface === 'settings') return;
  if (ws.workspaceSurface === 'list') ws.returnContext = captureReturnContext(ws);
  ws.settingsReturn = ws.workspaceSurface;
  ws.openMenu = null;
  ws.workspaceSurface = 'settings';
}

export async function closeSettings(ws: WorkspaceState) {
  if (ws.workspaceSurface !== 'settings') return;
  ws.openMenu = null;
  if (ws.settingsReturn === 'list') await restoreListContext(ws);
  else ws.workspaceSurface = ws.settingsReturn;
}

/** Creates the snippet under the default account, or updates `existing` in place. */
export async function saveSnippet(ws: WorkspaceState, existing: Snippet | null, name: string, body: string) {
  const accountId = existing?.account_id ?? ws.activeAccountId;
  if (!accountId || !name.trim() || !body.trim()) {
    return;
  }

  await core.saveSnippet(existing?.id, accountId, name.trim(), body.trim());
  await loadSnippets(ws);
}

export async function removeSnippet(ws: WorkspaceState, snippetId: string) {
  await core.deleteSnippet(snippetId);
  await loadSnippets(ws);
}

// ---- attachments ----

/** Files being read, by draft, with the names that failed. Discarding a draft removes it, which stops the rest. */
const attaching = new Map<string, Promise<string[]>>();

const fileNames = (names: string[]) => (names.length === 1 ? names[0]! : `${names.length} files`);

/** Attaches `files` to the open draft, after any still being read for it. */
export async function addComposerAttachments(ws: WorkspaceState, files: FileList | File[] | null) {
  const draftId = ws.composer?.draft.id;
  // Copied now: clearing the file input empties its list.
  const list = Array.from(files ?? []);
  if (!draftId || list.length === 0) {
    return;
  }

  const earlier = attaching.get(draftId);
  const reading = (async () => [...((await earlier) ?? []), ...(await attachFiles(ws, draftId, list))])();
  attaching.set(draftId, reading);
  await reading;
  if (attaching.get(draftId) === reading) attaching.delete(draftId);
}

/** Resolves to the names of the files that weren't attached, having said why. */
async function attachFiles(ws: WorkspaceState, draftId: string, files: File[]): Promise<string[]> {
  const tooLarge: string[] = [];
  const failed: string[] = [];
  const open = () => (ws.composer?.draft.id === draftId ? ws.composer.draft : null);

  for (const [index, file] of files.entries()) {
    const draft = open();
    const used = draft?.attachments.reduce((sum, attachment) => sum + (attachment.size ?? 0), 0) ?? 0;
    if (draft && used + file.size > MAX_ATTACHMENT_BYTES) {
      tooLarge.push(file.name);
      continue;
    }
    try {
      const attachment =
        draft &&
        (await core.addAttachment(file.name, file.type || 'application/octet-stream', new Uint8Array(await file.arrayBuffer())));
      if (!attaching.has(draftId)) return [];
      const current = open();
      if (!attachment || !current) {
        const names = files.slice(index).map((left) => left.name);
        showNotice(`${fileNames(names)} not attached: the draft was closed`);
        return [...tooLarge, ...failed, ...names];
      }
      updateComposerDraft(ws, { attachments: [...current.attachments, attachment] });
    } catch {
      if (!attaching.has(draftId)) return [];
      failed.push(file.name);
    }
  }

  const notices = [
    tooLarge.length > 0 && `${fileNames(tooLarge)} not attached: Gmail allows about 18 MB of files per message`,
    failed.length > 0 && `Couldn’t attach ${fileNames(failed)}`,
  ].filter(Boolean);
  if (notices.length > 0) showNotice(notices.join('. '));
  return [...tooLarge, ...failed];
}

export function removeComposerAttachment(ws: WorkspaceState, index: number) {
  if (!ws.composer) {
    return;
  }

  updateComposerDraft(ws, { attachments: ws.composer.draft.attachments.filter((_, i) => i !== index) });
}

export function formatAttachmentSize(size: number): string {
  if (size < 1024) {
    return `${size} B`;
  }

  if (size < 1024 * 1024) {
    return `${Math.round(size / 1024)} KB`;
  }

  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

export async function downloadAttachment(ws: WorkspaceState, attachment: Attachment) {
  if (!attachment.attachment_id) {
    return;
  }

  try {
    const bytes = await core.attachment(attachment.account_id, attachment.message_id, attachment.attachment_id);
    const url = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: attachment.mime_type || 'application/octet-stream' }));
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = attachment.filename;
    anchor.click();
    setTimeout(() => URL.revokeObjectURL(url), 10_000);
  } catch (error) {
    applySyncError(ws, error, 'Unable to download attachment.');
  }
}

// ---- reader & list ----

export async function closePrimaryDetail(ws: WorkspaceState) {
  settleComposer(ws);
  ws.threadDetail = null;
  await restoreListContext(ws);
  void loadMailboxes(ws);
}

/** Gmail's own shape, a div per line, the same as the macOS composer writes. */
export function toHtml(text: string): string {
  if (!text) return '';
  const escaped = text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/ {2}/g, ' &nbsp;');
  return escaped
    .split('\n')
    .map((line) => `<div>${line || '<br>'}</div>`)
    .join('');
}

export function onSearchInput(ws: WorkspaceState) {
  if (ws.timers.search) {
    clearTimeout(ws.timers.search);
  }

  ws.timers.search = setTimeout(() => {
    ws.workspaceSurface = 'list';
    void loadThreads(ws, { resetVisual: true });
  }, 250);
}
