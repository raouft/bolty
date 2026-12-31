const UNDO_STACK_LIMIT = 10;

export interface UndoEntry {
  label: string;
  at: number;
  undo: () => Promise<void>;
}

export class UndoState {
  entries = $state<UndoEntry[]>([]);

  constructor(private readonly onUndo?: () => void) {}

  get canUndo(): boolean {
    return this.entries.length > 0;
  }

  push(entry: UndoEntry) {
    this.entries = [...this.entries.slice(-(UNDO_STACK_LIMIT - 1)), entry];
  }

  async undoLast(): Promise<string | null> {
    const entry = this.entries.at(-1);
    if (!entry) {
      return null;
    }

    this.entries = this.entries.slice(0, -1);
    this.onUndo?.();
    await entry.undo();
    return entry.label;
  }
}
