// Dev builds send their logs to the WXT dev server, which appends them to ~/.local/state/bolty/extension-dev.log.
const LOG_URL = import.meta.env.WXT_DEV_LOG_URL;

const format = (value: unknown) => {
  if (value instanceof Error) return value.stack ?? `${value.name}: ${value.message}`;
  if (typeof value === 'string') return value;
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
};

/** Starts forwarding this context's warnings, errors and uncaught failures; returns a way to add lines. */
export function startDevLog(source: string): (line: string) => void {
  if (!LOG_URL) return () => {};
  let lines: string[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  const flush = () => {
    timer = undefined;
    const body = lines.join('\n');
    lines = [];
    fetch(LOG_URL, { method: 'POST', body }).catch(() => {});
  };
  const push = (line: string) => {
    lines.push(`${new Date().toISOString()} [${source}] ${line}`);
    timer ??= setTimeout(flush, 500);
  };
  for (const level of ['warn', 'error'] as const) {
    const original = console[level].bind(console);
    console[level] = (...args: unknown[]) => {
      original(...args);
      push(`${level.toUpperCase()} ${args.map(format).join(' ')}`);
    };
  }
  addEventListener('error', (event) => push(`UNCAUGHT ${format(event.error ?? event.message)}`));
  addEventListener('unhandledrejection', (event) => push(`UNHANDLED ${format(event.reason)}`));
  return push;
}
