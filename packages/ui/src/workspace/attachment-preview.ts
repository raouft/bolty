export type PreviewKind = 'image' | 'pdf' | 'text' | 'audio' | 'video';

// Senders often label files application/octet-stream, so the name decides first.
const BY_EXTENSION: Record<string, [PreviewKind, string]> = {
  pdf: ['pdf', 'application/pdf'],
  png: ['image', 'image/png'],
  jpg: ['image', 'image/jpeg'],
  jpeg: ['image', 'image/jpeg'],
  gif: ['image', 'image/gif'],
  webp: ['image', 'image/webp'],
  avif: ['image', 'image/avif'],
  bmp: ['image', 'image/bmp'],
  ico: ['image', 'image/x-icon'],
  svg: ['image', 'image/svg+xml'],
  mp3: ['audio', 'audio/mpeg'],
  m4a: ['audio', 'audio/mp4'],
  wav: ['audio', 'audio/wav'],
  ogg: ['audio', 'audio/ogg'],
  mp4: ['video', 'video/mp4'],
  m4v: ['video', 'video/mp4'],
  mov: ['video', 'video/mp4'],
  webm: ['video', 'video/webm'],
};
const TEXT_EXTENSION = /^(txt|log|md|csv|tsv|json|xml|ya?ml|html?|ics|vcf|eml|css|[cm]?[jt]sx?|py|rb|rs|go|swift|sh|sql|toml|ini|diff|patch)$/;
const TEXT_TYPE = /^(text\/.+|application\/(json|xml|csv|javascript))$/;

export function fileExtension(filename: string): string {
  const dot = filename.lastIndexOf('.');
  return dot >= 0 ? filename.slice(dot + 1) : '';
}

/** How the browser can show a file, and the type to show it as; null when it can't. HTML is only ever shown as source. */
export function previewKind(filename: string, mimeType: string): { kind: PreviewKind; type: string } | null {
  const extension = fileExtension(filename).toLowerCase();
  const known = BY_EXTENSION[extension];
  if (known) return { kind: known[0], type: known[1] };
  const type = mimeType.split(';')[0].trim().toLowerCase();
  if (TEXT_EXTENSION.test(extension) || TEXT_TYPE.test(type)) return { kind: 'text', type: 'text/plain' };
  if (type === 'application/pdf') return { kind: 'pdf', type };
  const media = /^(image|audio|video)\//.exec(type);
  return media ? { kind: media[1] as PreviewKind, type } : null;
}
