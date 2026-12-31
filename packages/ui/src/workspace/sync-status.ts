import type { AccountSummary, BootstrapProgress, SyncState, SyncStatus, Timestamp } from '../core';

const STATUS_PRIORITY: Record<SyncStatus, number> = { syncing: 3, error: 2, queued: 1, idle: 0 };

export interface SyncSummary {
  status: SyncStatus;
  /** Stalest account's last sync. */
  lastSyncedAt: Timestamp | null;
  pendingOperations: number;
  live: boolean;
  lastError: string | null;
  bootstrap: BootstrapProgress | null;
}

// One status for the single sync pill: busiest state wins, freshness is the
// stalest account's, and errors name the account they came from.
export function combineSyncStates(states: SyncState[], accounts: AccountSummary[]): SyncSummary | null {
  if (states.length === 0) {
    return null;
  }

  const busiest = [...states].sort((left, right) => STATUS_PRIORITY[right.status] - STATUS_PRIORITY[left.status])[0]!;
  const failing = states.find((state) => state.last_error);
  const emailFor = (accountId: string) => accounts.find((account) => account.id === accountId)?.email ?? accountId;
  const synced = states.map((state) => state.last_synced_at);
  return {
    status: busiest.status,
    lastSyncedAt: synced.every((at) => at !== undefined) ? Math.min(...(synced as number[])) : null,
    pendingOperations: states.reduce((sum, state) => sum + state.pending_operations, 0),
    live: states.every((state) => state.live),
    lastError: failing?.last_error
      ? states.length > 1
        ? `${emailFor(failing.account_id)}: ${failing.last_error}`
        : failing.last_error
      : null,
    // A newly added account still loading its inbox outranks another one's background backfill.
    bootstrap:
      states.find((state) => state.bootstrap && state.bootstrap.phase !== 'backfilling')?.bootstrap ??
      states.find((state) => state.bootstrap)?.bootstrap ??
      null,
  };
}
