import { describe, expect, it } from 'vitest';

import type { AccountSummary, SyncState } from '../core';

import { accountProblems, combineSyncStates } from './sync-status';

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
    );
    expect(combined?.status).toBe('syncing');
    expect(combined?.lastSyncedAt).toBe(Date.UTC(2026, 9, 11, 8));
  });

  it('has no freshness until every account has synced', () => {
    const combined = combineSyncStates([state({}), state({ account_id: 'acct-2', last_synced_at: undefined })]);
    expect(combined?.lastSyncedAt).toBeNull();
  });

  it('shows a new account loading its inbox over another account backfilling', () => {
    const combined = combineSyncStates(
      [
        state({ bootstrap: { phase: 'backfilling', completed: 3, total: 3, detail: undefined } }),
        state({ account_id: 'acct-2', bootstrap: { phase: 'loading-inbox', completed: 2, total: 3, detail: undefined } }),
      ],
    );
    expect(combined?.bootstrap?.phase).toBe('loading-inbox');
  });
});

describe('accountProblems', () => {
  it('names the account an error came from', () => {
    const failing = state({ account_id: 'acct-2', status: 'error', last_error: 'Token expired' });
    expect(accountProblems([state({}), failing], accounts).map(({ message }) => message)).toEqual([
      'two@example.com: Token expired',
    ]);
    expect(accountProblems([failing], accounts.slice(1))[0]?.message).toBe('Token expired');
  });

  it('keeps one id while a retry is running, so a closed error stays closed', () => {
    const ids = (['error', 'syncing', 'error'] as const).map(
      (status) => accountProblems([state({ status, last_error: 'boom' })], accounts)[0]?.id,
    );
    expect(new Set(ids).size).toBe(1);
  });

  it('asks a signed-out account to sign in instead of showing its last error', () => {
    const signedOut = { ...accounts[0]!, needs_sign_in: true };
    const [problem, ...rest] = accountProblems([state({ last_error: 'token error: sign-in required' })], [signedOut]);
    expect(rest).toEqual([]);
    expect(problem?.signIn).toBe('one@example.com');
    expect(problem?.message).not.toContain('token');
  });
});
