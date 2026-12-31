import type { Message, MessageViews, ThreadSummary, Timestamp } from '../core';
export { viewLabel } from '../ui-spec';

import { threadKey } from './model';

export type { ViewId } from '../core';

export function senderKey(thread: ThreadSummary): string {
  return (thread.participants[0] ?? '').trim().toLowerCase();
}

export function formatShortDate(value: Timestamp) {
  return new Date(value).toLocaleDateString([], {
    month: 'short',
    day: 'numeric',
  });
}

/** Names the year only when it isn't this one (DateText.dateTime). */
export function formatDateTime(value: Timestamp) {
  const date = new Date(value);
  return date.toLocaleString([], {
    year: date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric',
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  });
}

/** A reply on its way out: the core shows it in its thread before Gmail has it. */
export function isSending(message: Message) {
  return message.label_ids.includes('SENDING');
}

/** When a message arrived or was sent (DateText.message). */
export function formatMessageTime(message: Message) {
  return isSending(message) ? 'Sending…' : formatDateTime(message.received_at);
}

/** When a snooze, send or reminder lands: a weekday within the week, the date further out (DateText.wake). */
export function formatWake(value: Timestamp) {
  const date = new Date(value);
  if (date.toDateString() === new Date().toDateString()) {
    return date.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  }
  const withinWeek = value - Date.now() < 6 * 86_400_000;
  return date.toLocaleString(
    [],
    withinWeek
      ? { weekday: 'short', hour: 'numeric', minute: '2-digit' }
      : { weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' },
  );
}

/** "Monday, October 12, 2026 at 1:41 PM EDT", for a message's full header. */
export function formatFullDateTime(value: Timestamp) {
  return new Date(value).toLocaleString([], {
    weekday: 'long',
    year: 'numeric',
    month: 'long',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
    timeZoneName: 'short',
  });
}

export function formatListDate(value: Timestamp) {
  const date = new Date(value);
  const now = new Date();
  const sameDay = date.toDateString() === now.toDateString();
  if (sameDay) {
    return date.toLocaleTimeString([], {
      hour: 'numeric',
      minute: '2-digit',
    });
  }

  return date.toLocaleDateString([], {
    month: 'short',
    day: 'numeric',
  });
}

function startOfLocalDay(value: Date | Timestamp) {
  const date = typeof value === 'number' ? new Date(value) : value;
  return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

function getDayDistanceFromToday(value: Date | Timestamp) {
  const date = startOfLocalDay(value);
  const today = startOfLocalDay(new Date());
  return Math.round((today.getTime() - date.getTime()) / 86_400_000);
}

function formatMonthGroupLabel(value: Date | Timestamp) {
  const date = startOfLocalDay(value);
  const now = new Date();
  const sameYear = date.getFullYear() === now.getFullYear();
  return date.toLocaleDateString([], {
    month: 'long',
    ...(sameYear ? {} : { year: 'numeric' as const }),
  });
}

export interface ThreadGroup {
  key: string;
  label: string;
  threads: ThreadSummary[];
}

// Superhuman-style tiers: granular for recent mail, coarser further back.
// Today -> Yesterday -> Last 7 Days -> Earlier This Month -> by month.
// Tier is a pure function of the thread's day, so a date-sorted list always
// produces groups in order and empty tiers simply never appear.
function getGroupForDate(date: Date): { key: string; label: string } {
  const distance = getDayDistanceFromToday(date);
  if (distance <= 0) {
    return { key: 'today', label: 'Today' };
  }

  if (distance === 1) {
    return { key: 'yesterday', label: 'Yesterday' };
  }

  if (distance <= 6) {
    return { key: 'last-7-days', label: 'Last 7 Days' };
  }

  const now = new Date();
  const isCurrentMonth =
    date.getFullYear() === now.getFullYear() && date.getMonth() === now.getMonth();
  if (isCurrentMonth) {
    return { key: 'earlier-this-month', label: 'Earlier This Month' };
  }

  return {
    key: `month:${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}`,
    label: formatMonthGroupLabel(date),
  };
}

export type VirtualRow =
  | { kind: 'header'; key: string; label: string; count: number }
  | { kind: 'row'; key: string; thread: ThreadSummary; flatIndex: number };

export function filterVirtualItemsToRange<T extends { index: number }>(items: T[], itemCount: number): T[] {
  return items.filter((item) => item.index >= 0 && item.index < itemCount);
}

// Flatten day-grouped threads into a single list of virtualizer items (headers +
// rows) so a windowed renderer can index them uniformly. `flatIndex` is the row's
// position in the flat ordered thread list (matches ws.orderedThreads); `rowToItem`
// is the reverse map (ordered index -> item index) used to scroll a row into view.
export function flattenThreadGroups(groups: ThreadGroup[]): {
  items: VirtualRow[];
  rowToItem: number[];
} {
  const items: VirtualRow[] = [];
  const rowToItem: number[] = [];
  let flatIndex = 0;

  for (const group of groups) {
    items.push({ kind: 'header', key: group.key, label: group.label, count: group.threads.length });
    for (const thread of group.threads) {
      rowToItem[flatIndex] = items.length;
      items.push({ kind: 'row', key: threadKey(thread), thread, flatIndex });
      flatIndex += 1;
    }
  }

  return { items, rowToItem };
}

export function groupThreadsByDay(threads: ThreadSummary[]): ThreadGroup[] {
  const sortedThreads = [...threads].sort((a, b) => b.last_message_at - a.last_message_at);

  const groups: ThreadGroup[] = [];
  const groupsByKey = new Map<string, ThreadGroup>();

  for (const thread of sortedThreads) {
    const { key, label } = getGroupForDate(startOfLocalDay(thread.last_message_at));
    const existing = groupsByKey.get(key);
    if (existing) {
      existing.threads.push(thread);
      continue;
    }

    const group: ThreadGroup = { key, label, threads: [thread] };
    groupsByKey.set(key, group);
    groups.push(group);
  }

  return groups;
}

/** "Viewed 2 times", then each view on its own line, newest first (DateText.views). `limit` keeps a tooltip on screen. */
export function formatViews(views: MessageViews, limit = Infinity): string {
  const { count, first_at, last_at } = views;
  if (!count || !first_at || !last_at) return 'Not viewed yet';
  if (count === 1) return `Viewed ${formatDateTime(first_at)}`;
  // An older extension sends only the first and last.
  if (!views.times?.length) return `Viewed ${count} times, first ${formatDateTime(first_at)}, last ${formatDateTime(last_at)}`;
  const lines = views.times.slice(0, limit).map(formatDateTime);
  if (count > limit) lines.push(`${count - limit} earlier`);
  return [`Viewed ${count} times`, ...lines].join('\n');
}
