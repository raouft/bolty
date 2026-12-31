import { core, type CopiedMail, type ThreadSummary } from '../core';

import { sanitizeUserFacingErrorMessage } from './errors';
import { threadKey, type ThreadKey } from './model';
import { getToastState } from './toast.svelte';

/** How long the copy toast stays, and so how long a second ⌘C copies the conversation. */
const COPY_TOAST_MS = 5000;

/** Selected page text keeps the browser's own ⌘C. */
export function hasTextSelection(): boolean {
  const selection = window.getSelection();
  return !!selection && !selection.isCollapsed && selection.toString().trim() !== '';
}

/** Selects the newest email on screen; one with the keyboard handles ⌘A itself (email-body-frame.svelte). */
export function selectEmailText() {
  const doc = [...document.querySelectorAll<HTMLIFrameElement>('iframe[data-email-body]')].at(-1)?.contentDocument;
  if (!doc) return;
  doc.defaultView?.focus();
  doc.getSelection()?.selectAllChildren(doc.body);
}

/** ⌘C copies a message; ⌘C again within the toast copies the whole conversation. */
export function createMessageCopier({ pasteHint }: { pasteHint: boolean }) {
  const toast = getToastState();
  let lastCopy: { key: ThreadKey; whole: boolean; at: number; mail?: CopiedMail } | null = null;

  const copy = async (thread: ThreadSummary) => {
    if (thread.draft_id) return;
    const key = threadKey(thread);
    const whole =
      lastCopy?.key === key && !lastCopy.whole && Date.now() - lastCopy.at < COPY_TOAST_MS && thread.message_count > 1;
    const entry = { key, whole, at: Date.now() } as NonNullable<typeof lastCopy>;
    lastCopy = entry;
    const mail = core.copyThread(thread.account_id, thread.id, whole);
    try {
      // Promised items keep the keypress's permission to write while the core formats the copy.
      await navigator.clipboard.write([
        new ClipboardItem({
          'text/plain': mail.then((m) => new Blob([m.text], { type: 'text/plain' })),
          'text/html': mail.then((m) => new Blob([m.html], { type: 'text/html' })),
        }),
      ]);
      entry.mail = await mail;
    } catch (error) {
      if (lastCopy === entry) lastCopy = null;
      toast.show({
        message: `Couldn’t copy: ${sanitizeUserFacingErrorMessage(error instanceof Error ? error.message : String(error))}`,
        undoable: false,
      });
      return;
    }
    const paste = pasteHint ? ' Hit ⌘V to use as new draft.' : '';
    const message = whole
      ? `Conversation copied to clipboard.${paste}`
      : thread.message_count > 1
        ? `Message copied to clipboard.${paste} Hit ⌘C again to copy conversation.`
        : `Message copied to clipboard.${paste}`;
    toast.show({ message, undoable: false }, COPY_TOAST_MS);
  };

  return {
    copy,
    /** The last mail this page copied, so a paste of it brings its subject. */
    get lastMail() {
      return lastCopy?.mail;
    },
  };
}
