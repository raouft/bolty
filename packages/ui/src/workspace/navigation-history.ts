import type { ThreadKey } from './model';

export interface FocusHistoryState {
  boltyNavigation?: {
    surface: 'focus';
    threadKey: ThreadKey;
  };
}

function historyRecord(state: unknown): Record<string, unknown> {
  return state && typeof state === 'object' && !Array.isArray(state)
    ? (state as Record<string, unknown>)
    : {};
}

export function focusHistoryThread(state: unknown): ThreadKey | null {
  const navigation = historyRecord(state).boltyNavigation;
  if (!navigation || typeof navigation !== 'object') {
    return null;
  }

  const candidate = navigation as { surface?: unknown; threadKey?: unknown };
  return candidate.surface === 'focus' && typeof candidate.threadKey === 'string' && candidate.threadKey
    ? (candidate.threadKey as ThreadKey)
    : null;
}

export function focusHistoryState(state: unknown, key: ThreadKey): FocusHistoryState & Record<string, unknown> {
  return {
    ...historyRecord(state),
    boltyNavigation: { surface: 'focus', threadKey: key },
  };
}

export function clearFocusHistoryState(state: unknown): Record<string, unknown> {
  const { boltyNavigation: _navigation, ...listState } = historyRecord(state);
  return listState;
}

export function focusHistoryWriteMode(state: unknown): 'push' | 'replace' {
  return focusHistoryThread(state) ? 'replace' : 'push';
}
