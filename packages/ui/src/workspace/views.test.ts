import { describe, expect, it } from 'vitest';

import type { ThreadSummary } from '../core';

import { UI_SPEC, viewSpec } from '../ui-spec';

import { filterVirtualItemsToRange, flattenThreadGroups, formatDateTime, formatViews, type ThreadGroup } from './views';

function thread(id: string): ThreadSummary {
  return {
    id,
    account_id: 'acc',
    subject: id,
    snippet: '',
    participants: [],
    sender: { full_name: '', first_name: '', email: '' },
    senders: [],
    unread: false,
    starred: false,
    archived: false,
    last_message_at: Date.UTC(2026, 0, 1),
    has_attachments: false,
    label_ids: [],
    labels: [],
    sent: false,
    draft: false,
    draft_to: undefined,
    draft_id: undefined,
    spam: false,
    trash: false,
    muted: false,
    snoozed_until: undefined,
    snooze_kind: undefined,
    message_count: 1,
  };
}

function group(key: string, ...ids: string[]): ThreadGroup {
  return { key, label: key, threads: ids.map(thread) };
}

describe('flattenThreadGroups', () => {
  it('emits a ruled header for every date group including today', () => {
    const { items } = flattenThreadGroups([
      group('today', 't1', 't2'),
      group('yesterday', 'y1'),
    ]);

    expect(items.map((item) => item.kind)).toEqual(['header', 'row', 'row', 'header', 'row']);
    expect(items.filter((item) => item.kind === 'header')).toHaveLength(2);
  });

  it('assigns flatIndex in flat ordered sequence across groups', () => {
    const { items } = flattenThreadGroups([
      group('today', 't1', 't2'),
      group('yesterday', 'y1', 'y2'),
    ]);

    const rows = items.filter((item) => item.kind === 'row');
    expect(rows.map((r) => (r.kind === 'row' ? [r.thread.id, r.flatIndex] : null))).toEqual([
      ['t1', 0],
      ['t2', 1],
      ['y1', 2],
      ['y2', 3],
    ]);
  });

  it('maps ordered index back to the item index via rowToItem', () => {
    const { items, rowToItem } = flattenThreadGroups([
      group('today', 't1'),
      group('yesterday', 'y1'),
    ]);

    // flatIndex 1 (y1) sits after the header at items[1], so item index 2.
    expect(rowToItem[0]).toBe(1);
    expect(rowToItem[1]).toBe(3);
    for (let i = 0; i < rowToItem.length; i++) {
      const item = items[rowToItem[i]];
      expect(item.kind).toBe('row');
      expect(item.kind === 'row' && item.flatIndex).toBe(i);
    }
  });

  it('handles an empty group list', () => {
    expect(flattenThreadGroups([])).toEqual({ items: [], rowToItem: [] });
  });
});

describe('UI spec views', () => {
  it("uses Gmail's STARRED mailbox instead of intersecting with Inbox", () => {
    expect(viewSpec('starred').mailbox).toBe('starred');
  });
});

describe('filterVirtualItemsToRange', () => {
  it('drops stale virtualizer indices when a view shrinks', () => {
    const inboxWindow = [{ index: 0 }, { index: 1 }, { index: 48 }, { index: 49 }];

    expect(filterVirtualItemsToRange(inboxWindow, 2)).toEqual([{ index: 0 }, { index: 1 }]);
  });
});

describe('formatViews', () => {
  const at = (minute: number) => Date.UTC(2026, 0, 5, 12, minute);
  const views = (...times: number[]) => ({
    message_id: 'm', count: times.length, first_at: times.at(-1), last_at: times[0], times,
  });

  it('lists every view, newest first', () => {
    expect(formatViews(views())).toBe('Not viewed yet');
    expect(formatViews(views(at(1)))).toBe(`Viewed ${formatDateTime(at(1))}`);
    const [a, b, c] = [at(9), at(5), at(1)];
    expect(formatViews(views(a, b, c)).split('\n')).toEqual(['Viewed 3 times', ...[a, b, c].map(formatDateTime)]);
    expect(formatViews(views(a, b, c), 2).split('\n')).toEqual(['Viewed 3 times', ...[a, b].map(formatDateTime), '1 earlier']);
  });
});
