import { describe, expect, it } from 'vitest';

import { previewKind } from './attachment-preview';

describe('previewKind', () => {
  it('goes by the file name before the type the sender gave', () => {
    expect(previewKind('Invoice.PDF', 'application/octet-stream')).toEqual({ kind: 'pdf', type: 'application/pdf' });
    expect(previewKind('photo.jpg', 'text/html')).toEqual({ kind: 'image', type: 'image/jpeg' });
  });

  it('falls back to the type for names without a known extension', () => {
    expect(previewKind('scan', 'application/pdf; name=scan')).toEqual({ kind: 'pdf', type: 'application/pdf' });
    expect(previewKind('photo', 'image/heic')).toEqual({ kind: 'image', type: 'image/heic' });
  });

  it('never shows HTML as a page', () => {
    for (const file of [['page.html', 'text/html'], ['page', 'text/html'], ['page.htm', 'application/pdf']] as const) {
      expect(previewKind(file[0], file[1])).toEqual({ kind: 'text', type: 'text/plain' });
    }
  });

  it('has nothing for files a browser cannot show', () => {
    expect(previewKind('deck.pptx', 'application/vnd.openxmlformats-officedocument.presentationml.presentation')).toBeNull();
    expect(previewKind('archive.zip', 'application/zip')).toBeNull();
    expect(previewKind('page', 'application/xhtml+xml')).toBeNull();
  });
});
