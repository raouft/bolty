import { untrack } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';

import { compact, emailText, type EmailMatches, type EmailText } from '../components/find-in-email';
import { core, type ThreadDetail } from '../core';
import type { MessageFolds } from './message-folds.svelte';
import type { WorkspaceState } from './state.svelte';

/** Finds text in every email of the open thread, opening the collapsed ones that have it (macOS: ThreadFind.swift). */
export class ThreadFind {
  query = $state('');
  /** What each email on screen found, by message id. */
  readonly results = new SvelteMap<string, EmailMatches>();

  #ws: WorkspaceState;
  #detail: () => ThreadDetail | null;
  #at = $state(0);
  #texts = $state.raw<ReadonlyMap<string, EmailText>>(new Map());

  constructor(ws: WorkspaceState, detail: () => ThreadDetail | null, reading: MessageFolds) {
    this.#ws = ws;
    this.#detail = detail;

    $effect(() => {
      if (!ws.findOpen) return;
      return () => {
        this.query = '';
        this.#texts = new Map();
        reading.keepFound();
      };
    });

    $effect(() => {
      if (!ws.findOpen) return;
      const messages = this.#messages;
      const options = { appearance: 'Light' as const, font_base_url: '', block_trackers: true };
      let stale = false;
      void Promise.all(
        messages.map(async (message) => {
          const known = untrack(() => this.#texts).get(message.id);
          const read = async () => emailText((await core.renderEmail(message.body_html, message.body_text, message.has_html, options)).document);
          return [message.id, known ?? (await read().catch(() => ({ text: '', all: '' })))] as const;
        }),
      ).then((texts) => {
        if (!stale) this.#texts = new Map(texts);
      });
      return () => {
        stale = true;
      };
    });

    $effect(() => {
      const ids = this.#matching;
      if (ws.findOpen) untrack(() => reading.showFound(ids));
    });

    $effect(() => {
      void this.#needle;
      this.#at = 0;
    });
  }

  #needle = $derived.by(() => compact(this.query));
  /** The thread's emails; deleted ones count only once opened. */
  #messages = $derived.by(() => {
    const detail = this.#detail();
    const trashed = new Set(detail?.trashed_message_ids);
    return (detail?.messages ?? []).filter((message) => !trashed.has(message.id));
  });

  /** Replies repeat what they answer, so folded quotes are searched only when nothing else has the text. */
  readonly quotes = $derived.by(() => {
    if (!this.#needle || this.#texts.size === 0) return false;
    return ![...this.#texts.values()].some(({ text }) => text.includes(this.#needle));
  });

  #matching = $derived.by(() => {
    if (!this.#needle) return [];
    return [...this.#texts].filter(([, { text, all }]) => (this.quotes ? all : text).includes(this.#needle)).map(([id]) => id);
  });

  readonly total = $derived.by(() => [...this.results.values()].reduce((sum, { count }) => sum + count, 0));

  /** From 0; -1 when nothing matches. */
  readonly position = $derived.by(() => Math.min(this.#at, this.total - 1));

  /** Every email that should show matches has reported, so "No results" is final. */
  readonly settled = $derived.by(() => this.#texts.size > 0 && this.#matching.every((id) => this.results.has(id)));

  /** The current match: its email, and which of that email's matches it is. */
  readonly current = $derived.by(() => {
    let left = this.position;
    if (left < 0) return null;
    for (const { id } of this.#detail()?.messages ?? []) {
      const count = this.results.get(id)?.count ?? 0;
      if (left < count) return { id, index: left };
      left -= count;
    }
    return null;
  });

  /** For one email; null while nothing is searched. */
  request(id: string) {
    if (!this.#ws.findOpen || !this.#needle) return null;
    return { query: this.query, quotes: this.quotes, current: this.current?.id === id ? this.current.index : -1 };
  }

  step(direction: 1 | -1) {
    if (this.total > 0) this.#at = (this.position + direction + this.total) % this.total;
  }
}
