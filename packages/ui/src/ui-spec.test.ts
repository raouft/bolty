import { describe, expect, it } from 'vitest';

import { icons } from './icons';
import { gmailThreadUrl, UI_SPEC } from './ui-spec';

describe('UI_SPEC', () => {
  it('names only icons Bolty ships', () => {
    for (const view of UI_SPEC.views) expect(Object.keys(icons)).toContain(view.icon);
  });
});

describe('gmailThreadUrl', () => {
  it('names the account and the thread', () => {
    expect(gmailThreadUrl('me+x@example.com', '18c1')).toBe(
      'https://mail.google.com/mail/?authuser=me%2Bx%40example.com#all/18c1',
    );
  });
});
