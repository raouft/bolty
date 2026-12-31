import { describe, expect, it, vi } from 'vitest';

import { startFrameDocumentMeasurement } from './email-frame-lifecycle';

describe('startFrameDocumentMeasurement', () => {
  it('measures as soon as srcdoc content exists, before iframe load, and tracks later layout growth', () => {
    const callbacks: FrameRequestCallback[] = [];
    const measure = vi.fn();
    const observe = vi.fn();
    const disconnect = vi.fn();
    const resizeCallbacks: ResizeObserverCallback[] = [];
    let frameDocument: Document | null = null;

    const stop = startFrameDocumentMeasurement({
      getDocument: () => frameDocument,
      measure,
      requestFrame: (callback) => {
        callbacks.push(callback);
        return callbacks.length;
      },
      cancelFrame: vi.fn(),
      createResizeObserver: (callback) => {
        resizeCallbacks.push(callback);
        return { observe, disconnect } as unknown as ResizeObserver;
      },
    });

    expect(callbacks).toHaveLength(1);
    callbacks.shift()?.(0);
    expect(measure).not.toHaveBeenCalled();

    const body = { childNodes: [{}] } as unknown as HTMLElement;
    const documentElement = {} as HTMLElement;
    frameDocument = { body, documentElement } as unknown as Document;
    callbacks.shift()?.(16);

    expect(measure).toHaveBeenCalledTimes(1);
    expect(observe).toHaveBeenCalledWith(documentElement);
    expect(observe).toHaveBeenCalledWith(body);

    resizeCallbacks[0]?.([], {} as ResizeObserver);
    expect(measure).toHaveBeenCalledTimes(2);

    stop();
    expect(disconnect).toHaveBeenCalledTimes(1);
  });
});
