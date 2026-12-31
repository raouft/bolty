import type { AccountSummary, BootstrapProgress, SyncState, SyncStatus, Timestamp } from '../core';

import { sanitizeUserFacingErrorMessage } from './errors';

const STATUS_PRIORITY: Record<SyncStatus, number> = { syncing: 3, error: 2, queued: 1, idle: 0 };

export interface SyncSummary {
  status: SyncStatus;
  /** Stalest account's last sync. */
  lastSyncedAt: Timestamp | null;
  pendingOperations: number;
  live: boolean;
  bootstrap: BootstrapProgress | null;
}

/** What is wrong with one account; `id` stays the same for as long as the problem does. */
export interface AccountProblem {
  id: string;
  message: string;
  /** Set when the account has to sign in again. */
  signIn?: string;
}

/** Accounts that aren't syncing, in the user's order (AppModel.accountProblems). */
export function accountProblems(states: SyncState[], accounts: AccountSummary[]): AccountProblem[] {
  return accounts.flatMap((account): AccountProblem[] => {
    // The core stops syncing a signed-out account, so any error still held for it is old.
    if (account.needs_sign_in) {
      return [
        {
          id: `${account.id}:sign-in`,
          message: `${account.email} is signed out and isn’t syncing.`,
          signIn: account.email,
        },
      ];
    }
    const error = states.find((state) => state.account_id === account.id)?.last_error;
    if (!error) return [];
    const message = sanitizeUserFacingErrorMessage(error);
    return [{ id: `${account.id}:${error}`, message: accounts.length > 1 ? `${account.email}: ${message}` : message }];
  });
}

// One status for the single sync pill: busiest state wins, and freshness is the stalest account's.
export function combineSyncStates(states: SyncState[]): SyncSummary | null {
  if (states.length === 0) {
    return null;
  }

  const busiest = [...states].sort((left, right) => STATUS_PRIORITY[right.status] - STATUS_PRIORITY[left.status])[0]!;
  const synced = states.map((state) => state.last_synced_at);
  return {
    status: busiest.status,
    lastSyncedAt: synced.every((at) => at !== undefined) ? Math.min(...(synced as number[])) : null,
    pendingOperations: states.reduce((sum, state) => sum + state.pending_operations, 0),
    live: states.every((state) => state.live),
    // A newly added account still loading its inbox outranks another one's background backfill.
    bootstrap:
      states.find((state) => state.bootstrap && state.bootstrap.phase !== 'backfilling')?.bootstrap ??
      states.find((state) => state.bootstrap)?.bootstrap ??
      null,
  };
}
