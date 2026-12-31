import type { ThreadSummary } from '../core';

import { threadKey, type ThreadKey } from './model';

export class SelectionState {
  keys = $state<ReadonlySet<ThreadKey>>(new Set());
  /** Last row toggled via click; used for shift-click ranges. */
  lastAnchor: number | null = null;
  // Shift+J/K range state is plain: only consulted inside handlers, never rendered.
  // The row Shift+J/K started from, by thread: a sync can move or drop rows under an index.
  private shiftAnchor: ThreadKey | null = null;
  private baseSel: ReadonlySet<ThreadKey> | null = null;

  get count(): number {
    return this.keys.size;
  }

  has(key: ThreadKey): boolean {
    return this.keys.has(key);
  }

  toggle(key: ThreadKey, index?: number) {
    this.resetShift();
    const next = new Set(this.keys);
    if (next.has(key)) {
      next.delete(key);
    } else {
      next.add(key);
    }

    this.keys = next;
    if (index != null) {
      this.lastAnchor = index;
    }
  }

  selectRange(fromIdx: number, toIdx: number, threads: ThreadSummary[]) {
    this.resetShift();
    const [from, to] = fromIdx <= toIdx ? [fromIdx, toIdx] : [toIdx, fromIdx];
    const next = new Set(this.keys);
    for (let index = from; index <= to; index += 1) {
      const thread = threads[index];
      if (thread) {
        next.add(threadKey(thread));
      }
    }

    this.keys = next;
  }

  /**
   * Shift+J/K. The range is recomputed from the snapshot taken on the first
   * extend so stepping back shrinks the selection instead of accumulating.
   */
  extendKeyboard(direction: 1 | -1, currentIndex: number, threads: ThreadSummary[]): number {
    if (threads.length === 0) {
      return currentIndex;
    }

    const newIndex = Math.min(Math.max(currentIndex + direction, 0), threads.length - 1);
    const start = Math.min(Math.max(currentIndex, 0), threads.length - 1);
    // A new run, or one whose first row has left the list, starts here.
    const anchored = this.shiftAnchor === null ? -1 : threads.findIndex((thread) => threadKey(thread) === this.shiftAnchor);
    if (anchored < 0 || this.baseSel === null) {
      this.shiftAnchor = threadKey(threads[start]!);
      this.baseSel = new Set(this.keys);
    }
    const anchor = anchored < 0 ? start : anchored;

    const next = new Set(this.baseSel);
    const [from, to] = anchor <= newIndex ? [anchor, newIndex] : [newIndex, anchor];
    for (let index = from; index <= to; index += 1) {
      const thread = threads[index];
      if (thread) {
        next.add(threadKey(thread));
      }
    }

    this.keys = next;
    return newIndex;
  }

  selectAll(threads: ThreadSummary[]) {
    this.resetShift();
    this.keys = new Set(threads.map(threadKey));
  }

  invert(threads: ThreadSummary[]) {
    this.resetShift();
    this.keys = new Set(threads.map(threadKey).filter((key) => !this.keys.has(key)));
  }

  selectSameSender(key: string, threads: ThreadSummary[], senderKeyFn: (thread: ThreadSummary) => string) {
    this.resetShift();
    const next = new Set(this.keys);
    for (const thread of threads) {
      if (senderKeyFn(thread) === key) {
        next.add(threadKey(thread));
      }
    }

    this.keys = next;
  }

  clear() {
    this.resetShift();
    this.lastAnchor = null;
    this.keys = new Set();
  }

  private resetShift() {
    this.shiftAnchor = null;
    this.baseSel = null;
  }
}
