import { getUiPlatform } from './platform';

export interface PerformanceMetric {
  at: string;
  name: string;
  payload: Record<string, unknown>;
}

export interface FrameSummary {
  frameCount: number;
  averageFrameMs: number;
  maxFrameMs: number;
  slowFrames: number;
  severeFrames: number;
  estimatedDroppedFrames: number;
}

declare global {
  interface Window {
    __boltyPerformance?: {
      entries: PerformanceMetric[];
      snapshot: () => PerformanceMetric[];
      clear: () => void;
    };
  }
}

const MAX_METRICS = 250;
const entries: PerformanceMetric[] = [];
let readerScrollActiveUntil = 0;

function rounded(value: number) {
  return Math.round(value * 10) / 10;
}

export function summarizeFrameDeltas(deltas: number[]): FrameSummary {
  const maxFrameMs = deltas.length > 0 ? Math.max(...deltas) : 0;
  const total = deltas.reduce((sum, delta) => sum + delta, 0);
  return {
    frameCount: deltas.length,
    averageFrameMs: rounded(deltas.length > 0 ? total / deltas.length : 0),
    maxFrameMs: rounded(maxFrameMs),
    slowFrames: deltas.filter((delta) => delta > 24).length,
    severeFrames: deltas.filter((delta) => delta > 50).length,
    estimatedDroppedFrames: deltas.reduce(
      (sum, delta) => sum + Math.max(0, Math.round(delta / 16.67) - 1),
      0,
    ),
  };
}

function installWindowMetrics() {
  if (typeof window === 'undefined') return;
  window.__boltyPerformance ??= {
    entries,
    snapshot: () => entries.map((entry) => ({ ...entry, payload: { ...entry.payload } })),
    clear: () => entries.splice(0, entries.length),
  };
}

function isForegroundDocument() {
  return typeof document === 'undefined'
    || (document.visibilityState === 'visible' && document.hasFocus());
}

export function recordPerformanceMetric(
  name: string,
  payload: Record<string, unknown>,
  accountId: string | null = null,
) {
  const platform = getUiPlatform();
  if (!platform.isDev) return;

  const metric = { at: new Date().toISOString(), name, payload } satisfies PerformanceMetric;
  entries.push(metric);
  if (entries.length > MAX_METRICS) entries.splice(0, entries.length - MAX_METRICS);
  installWindowMetrics();
  console.info('[bolty][perf]', metric);
}

export function startGlobalPerformanceMonitoring(options: {
  accountId: () => string | null;
  context: () => Record<string, unknown>;
}) {
  const platform = getUiPlatform();
  if (!platform.isDev || typeof window === 'undefined') return () => undefined;
  installWindowMetrics();

  let observer: PerformanceObserver | null = null;
  if (typeof PerformanceObserver !== 'undefined') {
    try {
      observer = new PerformanceObserver((list) => {
        if (!isForegroundDocument()) return;
        for (const entry of list.getEntries()) {
          recordPerformanceMetric(
            'long-task',
            {
              durationMs: rounded(entry.duration),
              startedAtMs: rounded(entry.startTime),
              readerScrollActive: performance.now() < readerScrollActiveUntil,
              ...options.context(),
            },
            options.accountId(),
          );
        }
      });
      observer.observe({ type: 'longtask' });
    } catch {
      observer = null;
    }
  }

  const intervalMs = 500;
  let expectedAt = performance.now() + intervalMs;
  const lagTimer = window.setInterval(() => {
    const now = performance.now();
    const lagMs = now - expectedAt;
    expectedAt = now + intervalMs;
    // Chromium intentionally throttles timers when the app is backgrounded.
    // Those gaps are not UI stalls and would otherwise look like ~500 ms lag.
    if (!isForegroundDocument()) return;
    if (lagMs >= 100) {
      recordPerformanceMetric(
        'event-loop-lag',
        {
          lagMs: rounded(lagMs),
          readerScrollActive: now < readerScrollActiveUntil,
          ...options.context(),
        },
        options.accountId(),
      );
    }
  }, intervalMs);

  return () => {
    observer?.disconnect();
    window.clearInterval(lagTimer);
  };
}

function readerComplexity(element: HTMLElement) {
  const iframes = Array.from(element.querySelectorAll('iframe'));
  let domNodes = 0;
  let images = 0;
  let totalIframeHeight = 0;
  let largestIframeHeight = 0;
  for (const iframe of iframes) {
    totalIframeHeight += iframe.clientHeight;
    largestIframeHeight = Math.max(largestIframeHeight, iframe.clientHeight);
    const doc = iframe.contentDocument;
    if (doc) {
      domNodes += doc.getElementsByTagName('*').length;
      images += doc.images.length;
    }
  }
  return { iframeCount: iframes.length, totalIframeHeight, largestIframeHeight, domNodes, images };
}

export function startReaderScrollTracking(options: {
  element: HTMLElement;
  accountId: () => string | null;
  context: () => Record<string, unknown>;
  metricName?: 'reader-scroll' | 'list-scroll';
}) {
  const platform = getUiPlatform();
  if (!platform.isDev) return () => undefined;

  const deltas: number[] = [];
  let rafId: number | null = null;
  let lastFrameAt = 0;
  let burstStartedAt = 0;

  const finish = (now: number) => {
    const collectionStartedAt = performance.now();
    const complexity = readerComplexity(options.element);
    recordPerformanceMetric(
      options.metricName ?? 'reader-scroll',
      {
        durationMs: rounded(now - burstStartedAt),
        ...summarizeFrameDeltas(deltas),
        scrollTop: Math.round(options.element.scrollTop),
        scrollHeight: options.element.scrollHeight,
        viewportHeight: options.element.clientHeight,
        ...complexity,
        metricsCollectionMs: rounded(performance.now() - collectionStartedAt),
        ...options.context(),
      },
      options.accountId(),
    );
    deltas.length = 0;
    lastFrameAt = 0;
    burstStartedAt = 0;
    rafId = null;
  };

  const sample = (now: number) => {
    if (lastFrameAt > 0) deltas.push(now - lastFrameAt);
    lastFrameAt = now;
    if (now >= readerScrollActiveUntil) {
      finish(now);
      return;
    }
    rafId = requestAnimationFrame(sample);
  };

  const onScroll = () => {
    const now = performance.now();
    readerScrollActiveUntil = now + 180;
    if (rafId === null) {
      burstStartedAt = now;
      rafId = requestAnimationFrame(sample);
    }
  };

  options.element.addEventListener('scroll', onScroll, { passive: true });
  return () => {
    options.element.removeEventListener('scroll', onScroll);
    if (rafId !== null) cancelAnimationFrame(rafId);
  };
}
