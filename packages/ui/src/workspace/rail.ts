// The account rail's data and rules; macOS mirrors this in AppModel.swift (RailItem).
import type { AccountSummary } from '../core';

export type RailItem = { kind: 'all' } | { kind: 'account'; account: AccountSummary };

/** "All" only makes sense with 2+ accounts to choose between. */
export function railItems(accounts: readonly AccountSummary[]): RailItem[] {
  const items: RailItem[] = accounts.map((account) => ({ kind: 'account', account }));
  return accounts.length > 1 ? [{ kind: 'all' }, ...items] : items;
}

/** `filtered` is the query filter: empty means every account merged. */
export function isRailItemActive(item: RailItem, accounts: readonly AccountSummary[], filtered: readonly string[]): boolean {
  if (item.kind === 'all') return filtered.length === 0;
  return accounts.length === 1 || filtered.includes(item.account.id);
}

/** The stored filter as query ids: unknown accounts drop out, and all-selected means none (merged). */
export function effectiveAccountFilter(stored: readonly string[], accounts: readonly AccountSummary[]): string[] {
  const ids = accounts.map((account) => account.id).filter((id) => stored.includes(id));
  return ids.length === accounts.length ? [] : ids;
}

/** The filter a click produces. `additive` (⌘/Ctrl) toggles an account in the selection; picking every account is All. */
export function railFilterAfterClick(
  item: RailItem,
  accounts: readonly AccountSummary[],
  filtered: readonly string[],
  additive: boolean,
): string[] {
  if (item.kind === 'all') return [];
  const id = item.account.id;
  if (!additive) return [id];
  const next = filtered.includes(id) ? filtered.filter((other) => other !== id) : [...filtered, id];
  return next.length === accounts.length ? [] : next;
}

/** `g 1` is All and `g 2`..`g 9` the accounts in order; null past the connected accounts. */
export function railFilterForSlot(slot: number, accounts: readonly AccountSummary[]): string[] | null {
  if (slot === 1) return [];
  const account = accounts[slot - 2];
  return account ? [account.id] : null;
}

/** The account order is the user's: the first account is the default sender. */
export function defaultAccountId(accounts: readonly AccountSummary[]): string | null {
  return accounts[0]?.id ?? null;
}

/** New mail is sent from the account on screen, else from the default one. */
export function composeAccountId(filtered: readonly string[], defaultId: string | null): string | null {
  return filtered.length === 1 ? filtered[0]! : defaultId;
}

/** Badge text for an unread count; null hides it. */
export function railBadge(count: number): string | null {
  if (count <= 0) return null;
  return count > 99 ? '99+' : String(count);
}

// ---- drag to reorder ----

/** A 32pt tile plus the rail's 4pt gap. */
export const RAIL_PITCH = 44;
/** Movement before a press becomes a drag; below it the gesture is still a click. */
export const DRAG_THRESHOLD = 4;

/** The drag carries the ids it started with, so a stale index never picks the wrong account. `from` and `over` index that list (not the rail, which has All first). */
export type RailDrag =
  | { phase: 'idle' }
  | { phase: 'pressed'; id: string; ids: readonly string[]; from: number; startY: number }
  | { phase: 'dragging'; id: string; ids: readonly string[]; from: number; startY: number; dy: number; over: number }
  | { phase: 'committing'; id: string; ids: readonly string[]; from: number; over: number; order: readonly string[] };

export type RailDragEvent =
  | { type: 'press'; id: string; ids: readonly string[]; y: number }
  | { type: 'move'; y: number }
  | { type: 'release' }
  | { type: 'cancel' }
  | { type: 'accountsChanged'; ids: readonly string[] }
  | { type: 'settle' };

export const IDLE_DRAG: RailDrag = { phase: 'idle' };

/** Slot the tile lands in when dragged `dy` points from slot `from`, kept between the first and last account. */
export function dropIndex(from: number, dy: number, count: number, pitch = RAIL_PITCH): number {
  return Math.min(count - 1, Math.max(0, from + Math.round(dy / pitch)));
}

/** `items` with the one at `from` moved to `to`. */
export function moveItem<T>(items: readonly T[], from: number, to: number): T[] {
  const next = [...items];
  if (from === to || from < 0 || from >= next.length) return next;
  const [moved] = next.splice(from, 1);
  next.splice(Math.min(Math.max(to, 0), next.length), 0, moved!);
  return next;
}

function sameIds(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((id, i) => id === b[i]);
}

/**
 * Release commits at once (the slide that follows is presentation only). Any change to the account list
 * while pressed or dragging cancels, so the drop can never apply to different accounts than were lifted.
 */
export function railDragReduce(state: RailDrag, event: RailDragEvent): RailDrag {
  switch (event.type) {
    case 'press': {
      const from = event.ids.indexOf(event.id);
      return state.phase === 'idle' && event.ids.length > 1 && from >= 0
        ? { phase: 'pressed', id: event.id, ids: event.ids, from, startY: event.y }
        : state;
    }
    case 'move': {
      if (state.phase !== 'pressed' && state.phase !== 'dragging') return state;
      const dy = event.y - state.startY;
      if (state.phase === 'pressed' && Math.abs(dy) < DRAG_THRESHOLD) return state;
      const { id, ids, from, startY } = state;
      return { phase: 'dragging', id, ids, from, startY, dy, over: dropIndex(from, dy, ids.length) };
    }
    case 'release':
      if (state.phase === 'pressed') return IDLE_DRAG;
      if (state.phase === 'dragging') {
        const { id, ids, from, over } = state;
        return { phase: 'committing', id, ids, from, over, order: moveItem(ids, from, over) };
      }
      return state;
    case 'cancel':
      return state.phase === 'committing' ? state : IDLE_DRAG;
    case 'accountsChanged':
      if (state.phase === 'pressed' || state.phase === 'dragging') return sameIds(state.ids, event.ids) ? state : IDLE_DRAG;
      if (state.phase === 'committing') return sameIds(state.ids, event.ids) || sameIds(state.order, event.ids) ? state : IDLE_DRAG;
      return state;
    case 'settle':
      return state.phase === 'committing' ? IDLE_DRAG : state;
  }
}

/** The accounts as the rail lays them out: a committing drag keeps the pre-drop order while its slide plays. */
export function railAccounts<T extends { id: string }>(state: RailDrag, accounts: readonly T[]): readonly T[] {
  if (state.phase !== 'committing') return accounts;
  const byId = new Map(accounts.map((account) => [account.id, account]));
  return state.ids.flatMap((id) => byId.get(id) ?? []);
}

/** Where the tile at account `index` sits relative to its slot: the lifted tile follows the pointer, the rest open a gap at `over`. */
export function dragOffset(state: RailDrag, index: number, pitch = RAIL_PITCH): number {
  if (state.phase !== 'dragging' && state.phase !== 'committing') return 0;
  const { from, over } = state;
  const count = state.ids.length;
  if (index === from) {
    if (state.phase === 'committing') return (over - from) * pitch;
    return Math.min((count - 1 - from) * pitch, Math.max(-from * pitch, state.dy));
  }
  if (from < over && index > from && index <= over) return -pitch;
  if (from > over && index >= over && index < from) return pitch;
  return 0;
}

/** The account ids a finished drag produced; null when nothing moved. */
export function draggedOrder(state: RailDrag): string[] | null {
  if (state.phase !== 'committing' || state.from === state.over) return null;
  return [...state.order];
}
