import { untrack } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';

import type { ThreadDetail } from '../core';
import { isSending } from './views';

/** Which messages of a thread show open, and which runs of collapsed ones fold behind one "Show N more messages" line. */
export class MessageFolds {
  #detail: () => ThreadDetail | null;
  // Fixed when the thread opens, so marking it read doesn't collapse what you're reading.
  #openedKey = '';
  #initialOpen = new Set<string>();
  #toggled = new SvelteSet<string>();
  #showAll = $state(false);

  constructor(detail: () => ThreadDetail | null) {
    this.#detail = detail;
    $effect(() => {
      void this.#key;
      untrack(() => {
        this.#toggled.clear();
        this.#showAll = false;
      });
    });
  }

  #key = $derived.by(() => {
    const thread = this.#detail()?.thread;
    return thread ? `${thread.account_id}:${thread.id}` : '';
  });

  // The reply going out, its thread, and the messages it was shown with.
  #sending: { id: string; thread: string; shown: Set<string> } | null = null;

  // Gmail's copy of a sent reply has a new id; under the reply's own it updates in place instead of loading again.
  #keys = $derived.by(() => {
    const keys = new Map<string, string>();
    const messages = this.#detail()?.messages ?? [];
    const last = messages.at(-1);
    if (last && isSending(last)) {
      this.#sending = { id: last.id, thread: this.#key, shown: new Set(messages.map((message) => message.id)) };
    } else if (last && this.#sending?.thread === this.#key) {
      const { id, shown } = this.#sending;
      const sent = messages.find((message) => !shown.has(message.id) && message.label_ids.includes('SENT'));
      if (sent) keys.set(sent.id, id);
    }
    return keys;
  });

  keyOf(id: string) {
    return this.#keys.get(id) ?? id;
  }

  /** The newest message always stays open; only earlier ones collapse. */
  readonly newestId = $derived.by(() => {
    const ids = this.#detail()?.open_message_ids ?? [];
    return ids[ids.length - 1] ?? null;
  });

  readonly openIds = $derived.by(() => {
    const detail = this.#detail();
    if (!detail) return new Set<string>();
    if (this.#key !== this.#openedKey) {
      this.#openedKey = this.#key;
      this.#initialOpen = new Set(detail.open_message_ids);
    }
    const open = new Set(this.#initialOpen);
    for (const id of this.#toggled) {
      if (open.has(id)) open.delete(id);
      else open.add(id);
    }
    // Includes a newest message that arrives while reading.
    if (this.newestId) open.add(this.newestId);
    return open;
  });

  /** Runs of two or more collapsed messages after the first: `starts` maps each run's first index to its length. */
  readonly folds = $derived.by(() => {
    const messages = this.#detail()?.messages ?? [];
    const starts = new Map<number, number>();
    const hidden = new Set<number>();
    if (this.#showAll) return { starts, hidden };
    let start = -1;
    for (let i = 1; i <= messages.length; i++) {
      if (i < messages.length && !this.openIds.has(messages[i].id)) {
        if (start < 0) start = i;
        continue;
      }
      if (start >= 0 && i - start >= 2) {
        starts.set(start, i - start);
        for (let j = start; j < i; j++) hidden.add(j);
      }
      start = -1;
    }
    return { starts, hidden };
  });

  toggle(id: string) {
    if (this.#toggled.has(id)) this.#toggled.delete(id);
    else this.#toggled.add(id);
  }

  showAll() {
    this.#showAll = true;
  }
}
