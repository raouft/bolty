import { describe, expect, it } from 'vitest';

import { summarizeFrameDeltas } from './performance';

describe('summarizeFrameDeltas', () => {
  it('summarizes smooth and dropped reader frames', () => {
    expect(summarizeFrameDeltas([16, 17, 25, 55])).toEqual({
      frameCount: 4,
      averageFrameMs: 28.3,
      maxFrameMs: 55,
      slowFrames: 2,
      severeFrames: 1,
      estimatedDroppedFrames: 2,
    });
  });

  it('handles an empty sample', () => {
    expect(summarizeFrameDeltas([])).toEqual({
      frameCount: 0,
      averageFrameMs: 0,
      maxFrameMs: 0,
      slowFrames: 0,
      severeFrames: 0,
      estimatedDroppedFrames: 0,
    });
  });
});
