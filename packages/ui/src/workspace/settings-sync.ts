/** Orders settings writes and decides when a read of the core may overwrite what is on screen. */
export type SettingsRead = { seq: number; edits: number; duringWrite: boolean };

export class SettingsSync {
  private edits = 0;
  private reads = 0;
  private inFlight = 0;
  private tail: Promise<void> = Promise.resolve();

  get revision(): number {
    return this.edits;
  }

  /** Marks a local edit; reads that started earlier are now stale. */
  edit(): void {
    this.edits += 1;
  }

  /** Call before reading the core. */
  beginRead(): SettingsRead {
    this.reads += 1;
    return { seq: this.reads, edits: this.edits, duringWrite: this.inFlight > 0 };
  }

  /** A read applies only if it began with no write pending, no edit or write happened since, and no newer read began. */
  accepts(read: SettingsRead): boolean {
    return !read.duringWrite && read.edits === this.edits && read.seq === this.reads && this.inFlight === 0;
  }

  /** Runs `write` after earlier writes; `settled` runs once the queue drains. `write` must not reject. */
  enqueue(write: () => Promise<void>, settled: () => Promise<void>): Promise<void> {
    this.inFlight += 1;
    const run = this.tail.then(write);
    this.tail = run;
    return run.then(() => {
      this.inFlight -= 1;
      return this.inFlight === 0 ? settled() : undefined;
    });
  }
}
