import { describe, expect, it } from 'vitest';

import { emptyStateCopy } from './empty-state';

describe('emptyStateCopy', () => {
  it('names the search before anything else', () => {
    expect(emptyStateCopy('inbox', '  invoice ').title).toBe('No results for “invoice”');
  });

  it('falls back to the view', () => {
    expect(emptyStateCopy('trash', '')).toEqual({ title: 'Trash is empty', body: 'Deleted conversations stay here for 30 days.' });
  });
});
