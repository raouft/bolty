import { core, type Attachment } from '../core';

// Quoted references may hold anything but their quote; bare ones (CSS `url()`) end sooner.
const CID_URL = /(?<=(["']))cid:(.+?)(?=\1)|cid:([^"'\s)<>]+)/gi;
const URL_LIMIT = 200;
// Blob URLs stay stable per attachment so the frame's content key (and its cached height) survives re-renders.
const urls = new Map<string, Promise<string | null>>();

/** Senders write the same id percent-encoded, entity-encoded or in another case than the part's own header. */
function normalize(value: string) {
  const plain = value.replace(/&amp;/gi, '&').replace(/&(?:#0*64|#x0*40|commat);/gi, '@').replace(/^<|>$/g, '');
  try {
    return decodeURIComponent(plain).trim().toLowerCase();
  } catch {
    return plain.trim().toLowerCase();
  }
}

/** Replaces each `cid:` reference that `resolved` knows, by normalized id, with its URL. */
export function replaceCidUrls(document: string, resolved: ReadonlyMap<string, string>) {
  return document.replace(CID_URL, (match, _quote, quoted: string, bare: string) => resolved.get(normalize(quoted ?? bare)) ?? match);
}

export function cidReferences(document: string) {
  return new Set(Array.from(document.matchAll(CID_URL), ([, , quoted, bare]) => normalize(quoted ?? bare)));
}

function blobUrl(attachment: Attachment, attachmentId: string) {
  const key = `${attachment.account_id}:${attachment.message_id}:${attachmentId}`;
  let url = urls.get(key);
  if (!url) {
    url = core
      .attachment(attachment.account_id, attachment.message_id, attachmentId)
      .then((bytes) => URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: attachment.mime_type })))
      .catch(() => {
        urls.delete(key);
        return null;
      });
    if (urls.size >= URL_LIMIT) {
      const [oldestKey, oldest] = urls.entries().next().value!;
      urls.delete(oldestKey);
      void oldest.then((value) => value && URL.revokeObjectURL(value));
    }
    urls.set(key, url);
  }
  return url;
}

/** Points the email's `cid:` images at its attachments; null when there is nothing to resolve. */
export async function resolveInlineImages(document: string, attachments: readonly Attachment[]) {
  const wanted = cidReferences(document);
  const matches = attachments.filter((a) => a.content_id && a.attachment_id && wanted.has(normalize(a.content_id)));
  if (!matches.length) {
    return null;
  }
  const resolved = new Map<string, string>();
  await Promise.all(
    matches.map(async (attachment) => {
      const url = await blobUrl(attachment, attachment.attachment_id!);
      if (url) resolved.set(normalize(attachment.content_id!), url);
    }),
  );
  return resolved.size ? replaceCidUrls(document, resolved) : null;
}
