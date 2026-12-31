import { describe, expect, it } from 'vitest';

import type { AccountSummary, SyncState } from '../core';

import { combineSyncStates } from './sync-status';

function state(overrides: Partial<SyncState>): SyncState {
  return {
    account_id: 'acct-1',
    status: 'idle',
    last_synced_at: Date.UTC(2026, 9, 11, 10),
    pending_operations: 0,
    last_error: undefined,
    live: true,
    bootstrap: undefined,
    ...overrides,
  };
}

const accounts = [
  { id: 'acct-1', email: 'one@example.com' },
  { id: 'acct-2', email: 'two@example.com' },
] as AccountSummary[];

describe('combineSyncStates', () => {
  it('shows syncing while any account syncs and keeps the stalest freshness', () => {
    const combined = combineSyncStates(
      [state({}), state({ account_id: 'acct-2', status: 'syncing', last_synced_at: Date.UTC(2026, 9, 11, 8) })],
      accounts,
    );
    expect(combined?.status).toBe('syncing');
    expect(combined?.lastSyncedAt).toBe(Date.UTC(2026, 9, 11, 8));
  });

  it('names the account an error came from', () => {
    const combined = combineSyncStates(
      [state({}), state({ account_id: 'acct-2', status: 'error', last_error: 'Token expired' })],
      accounts,
    );
    expect(combined?.status).toBe('error');
    expect(combined?.lastError).toBe('two@example.com: Token expired');
  });

  it('has no freshness until every account has synced', () => {
    const combined = combineSyncStates([state({}), state({ account_id: 'acct-2', last_synced_at: undefined })], accounts);
    expect(combined?.lastSyncedAt).toBeNull();
  });

  it('shows a new account loading its inbox over another account backfilling', () => {
    const combined = combineSyncStates(
      [
        state({ bootstrap: { phase: 'backfilling', completed: 3, total: 3, detail: undefined } }),
        state({ account_id: 'acct-2', bootstrap: { phase: 'loading-inbox', completed: 2, total: 3, detail: undefined } }),
      ],
      accounts,
    );
    expect(combined?.bootstrap?.phase).toBe('loading-inbox');
  });
});
