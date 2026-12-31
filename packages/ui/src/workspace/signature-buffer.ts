import { core } from '../core';

/** The editor's text, the last text the core confirmed, and the account both belong to. */
export type SignatureBuffer = { accountId: string; text: string; saved: string };

export const isDirty = (buffer: SignatureBuffer): boolean => buffer.text.trim() !== buffer.saved;

/**
 * Folds a load result into the buffer. A result for an account that is no longer selected is dropped;
 * a refresh of the same account only lands when the editor holds no unsaved typing, and unsaved typing
 * for another account is never replaced (the caller flushes it first).
 */
export function applyLoad(current: SignatureBuffer | null, selectedId: string | null, accountId: string, stored: string): SignatureBuffer | null {
  if (accountId !== selectedId) return current;
  if (current && current.accountId !== accountId && isDirty(current)) return current;
  if (!current || current.accountId !== accountId) return { accountId, text: stored, saved: stored };
  if (stored !== current.saved && !isDirty(current)) return { accountId, text: stored, saved: stored };
  return current;
}

/** Writes to the buffer's own account; the returned buffer is saved only once the core accepted it. Rejects on failure. */
export async function saveBuffer(buffer: SignatureBuffer): Promise<SignatureBuffer> {
  const text = buffer.text.trim();
  await core.setSignature(buffer.accountId, text);
  return { ...buffer, saved: text };
}
