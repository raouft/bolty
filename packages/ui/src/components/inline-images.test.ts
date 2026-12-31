import { describe, expect, it } from 'vitest';

import { cidReferences, replaceCidUrls } from './inline-images';

describe('inline images', () => {
  const html = '<img src="cid:image001.png@01DC4A"><img src=\'CID:logo%40x\'><img src="cid:missing@x">';

  it('finds every cid reference, normalized', () => {
    expect(cidReferences(html)).toEqual(new Set(['image001.png@01dc4a', 'logo@x', 'missing@x']));
  });

  it('swaps known references and leaves the rest', () => {
    const resolved = new Map([
      ['image001.png@01dc4a', 'blob:a'],
      ['logo@x', 'blob:b'],
    ]);
    expect(replaceCidUrls(html, resolved)).toBe('<img src="blob:a"><img src=\'blob:b\'><img src="cid:missing@x">');
  });

  it('matches encoded ids, ids with brackets, and CSS urls', () => {
    expect(cidReferences('<img src="cid:a&amp;b (1).png"><td style="background:url(cid:BG@X)">')).toEqual(new Set(['a&b (1).png', 'bg@x']));
  });
});
