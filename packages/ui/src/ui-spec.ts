import spec from '@bolty/core-wasm/ui-spec.json';

import type { Command, ThreadAction, UiSpec, ViewId, ViewSpec } from './core';
import type { IconName } from './icons';

/** Views, key bindings, help and palette entries, defined once in Rust (`bolty_model::ui`). */
export const UI_SPEC = spec as UiSpec;

const views = new Map<ViewId, ViewSpec>(UI_SPEC.views.map((view) => [view.id, view]));

export function viewSpec(id: ViewId): ViewSpec {
  return views.get(id)!;
}

/** Spec icon names are checked against `icons` in ui-spec.test.ts. */
export function viewIcon(id: ViewId): IconName {
  return viewSpec(id).icon as IconName;
}

export function viewLabel(id: ViewId): string {
  return viewSpec(id).label;
}

/** Whether `action` takes a thread out of `view`. */
export function leavesView(action: ThreadAction, view: ViewId): boolean {
  return UI_SPEC.leaves.some((rule) => rule.action === action && rule.views.includes(view));
}

/** Keys that start a sequence, like the `g` of `g i`. */
export const SEQUENCE_KEYS: ReadonlySet<string> = new Set(UI_SPEC.keys.flatMap((binding) => binding.after ?? []));

/** A thread's page in Gmail, signed in to the account it's in. */
export function gmailThreadUrl(email: string, threadId: string): string {
  return UI_SPEC.gmail_thread_url.replace('{email}', encodeURIComponent(email)).replace('{thread}', threadId);
}

const NAMED_KEYS = new Set(['Tab', 'Enter', 'ArrowDown', 'ArrowUp']);

/** The command bound to a key press; `after` is the first key of a sequence, while one is pending. */
export function commandForKey(event: KeyboardEvent, after: string | null): Command | null {
  const command = event.metaKey || event.ctrlKey;
  const option = event.altKey;
  const named = NAMED_KEYS.has(event.key);
  // Option+A types "å" on macOS, so read the physical key.
  let key = option && event.code.startsWith('Key') ? event.code.slice(3) : event.key;
  if (command || option) key = key.toLowerCase();
  const binding = UI_SPEC.keys.find(
    (b) =>
      b.key === key &&
      b.command === command &&
      b.option === option &&
      (b.after ?? null) === after &&
      (!named || b.shift === event.shiftKey),
  );
  return binding?.action ?? null;
}
