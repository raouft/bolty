// The composer's HTML in and out (macOS: emailHTML in RichTextEditor.swift). Mail HTML is untrusted, so the
// editor shows a safe version and keeps what it can't show in one attribute, put back on the way out.

/** The part of a DOM node read here, so this also runs without a DOM. */
export interface NodeLike {
  nodeType: number;
  nodeName: string;
  nodeValue: string | null;
  childNodes: ArrayLike<NodeLike>;
  attributes?: ArrayLike<Attribute>;
}
interface Attribute {
  name: string;
  value: string;
}

/** On an element in the editor: its original attributes that aren't shown as they were, as JSON. */
export const KEPT = 'data-bolty';

const set = (names: string) => new Set(names.split(' '));

const ELEMENTS = set(
  'a abbr acronym address article aside b bdi bdo big blockquote br caption center cite code col colgroup dd del dfn dir div dl dt em figcaption figure font footer h1 h2 h3 h4 h5 h6 header hr i img ins kbd li main mark nav ol p picture pre q rp rt ruby s samp section small source span strike strong sub sup table tbody td tfoot th thead time tr tt u ul var wbr',
);
/** Gone with everything inside; any other unknown element (a form, a button) leaves its content behind. */
const DROPPED = set(
  'applet audio base canvas embed frame frameset head iframe input link math meta noembed noframes noscript object script select style svg template textarea title video',
);
const BLOCKS = set(
  'address article aside blockquote caption center dd dir div dl dt figcaption figure footer h1 h2 h3 h4 h5 h6 header hr li main nav ol p pre section table tbody tfoot thead tr ul',
);
const VOID = set('br col hr img source wbr');
const SHOWN = set(
  'align alt bgcolor border cellpadding cellspacing color cols colspan dir face height hspace lang noshade nowrap rel reversed rowspan rules scope size span start target title type valign value vspace width',
);
const NEVER = set('action autofocus contenteditable formaction ping popover srcdoc');

const IMAGE_PLACEHOLDER = `data:image/svg+xml,${encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" width="96" height="64" viewBox="0 0 96 64" preserveAspectRatio="xMidYMid slice"><rect width="96" height="64" fill="#8883"/><path d="M34 44l10-13 7 9 5-6 8 10z" fill="#8889"/><circle cx="57" cy="25" r="3.5" fill="#8889"/></svg>',
)}`;

const tagOf = (node: NodeLike) => node.nodeName.toLowerCase();
const isText = (node: NodeLike) => node.nodeType === 3;
const isElement = (node: NodeLike) => node.nodeType === 1;
const children = (node: NodeLike) => Array.from(node.childNodes);
const attribute = (node: NodeLike, name: string) => Array.from(node.attributes ?? []).find((a) => a.name === name)?.value;

export const escapeHtml = (text: string) =>
  text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/\u00a0/g, '&nbsp;');
const escapeAttribute = (value: string) => escapeHtml(value).replace(/"/g, '&quot;');

export function elementRule(tag: string): 'keep' | 'drop' | 'unwrap' {
  return ELEMENTS.has(tag) ? 'keep' : DROPPED.has(tag) ? 'drop' : 'unwrap';
}

/** A URL's scheme as the browser reads it, which skips control characters and spaces. */
function schemeOf(url: string) {
  return /^([a-z][a-z0-9+.-]*):/i.exec(url.replace(/[\u0000-\u0020]/g, ''))?.[1]?.toLowerCase() ?? null;
}

export function isSafeLink(url: string): boolean {
  const scheme = schemeOf(url);
  return scheme === null || ['http', 'https', 'mailto', 'tel', 'sms', 'ftp', 'cid'].includes(scheme);
}

/** What someone typed as a link, as a URL; null when it isn't one. */
export function linkUrl(input: string): string | null {
  const text = input.trim();
  if (!text || /\s/.test(text)) return null;
  if (/^(https?:\/\/|mailto:|tel:)./i.test(text)) return text;
  if (/^[^@/:]+@[^@/:]+\.[^@/:]+$/.test(text)) return `mailto:${text}`;
  return /^[^\s/:@]+\.[^\s/:@]{2,}(:\d+)?([/?#]|$)/.test(text) ? `https://${text}` : null;
}

/** A URL on its own, as copied from an address bar. */
export const pastedUrl = (text: string) => (/^(https?:\/\/|mailto:)\S+$/i.test(text.trim()) ? text.trim() : null);

/** The list that text typed at the start of a line, up to its space, asks for (macOS: autoformat in TextFormatting.swift). */
export function listMarker(typed: string): 'bulleted' | 'numbered' | null {
  if (/^[-*][ \u00a0]$/.test(typed)) return 'bulleted';
  return /^1[.)][ \u00a0]$/.test(typed) ? 'numbered' : null;
}

/** The address `text` ends with, short of punctuation and a space after it. */
export function typedUrl(text: string): { start: number; end: number; url: string } | null {
  const found = /(?:^|[\s(])((?:https?:\/\/|www\.)[^\s<>"]*[^\s<>"'.,;:!?)\]])[.,;:!?)\]'"]*\s?$/i.exec(text);
  const url = found && linkUrl(found[1]!);
  if (!url) return null;
  const start = found.index + found[0].indexOf(found[1]!);
  return { start, end: start + found[1]!.length, url };
}

/** Splits off declarations that could load something. An escape or a comment could hide one, so those hold back it all. */
export function splitStyle(css: string): { shown: string; held: string } {
  if (/\\|\/\*/.test(css)) return { shown: '', held: css };
  const shown: string[] = [];
  const held: string[] = [];
  for (const declaration of css.match(/(?:"[^"]*"|'[^']*'|\([^)]*\)|[^;])+/g) ?? []) {
    if (declaration.trim()) (/url|image|src|expression/i.test(declaration) ? held : shown).push(declaration.trim());
  }
  return { shown: shown.join('; '), held: held.join('; ') };
}

/** What an element from the mail shows in the editor, with the rest under `KEPT`. */
export function editorAttributes(tag: string, attributes: ArrayLike<Attribute>): [string, string][] {
  const shown: [string, string][] = [];
  const kept: [string, string][] = [];
  for (const { name: raw, value } of Array.from(attributes)) {
    const name = raw.toLowerCase();
    if (!/^[a-z_][\w:.-]*$/.test(name) || name.startsWith('on') || name === KEPT || NEVER.has(name)) continue;
    if (name === 'href') {
      if (isSafeLink(value)) shown.push([name, value]);
    } else if (name === 'style') {
      const { shown: style } = splitStyle(value);
      if (style) shown.push([name, style]);
      kept.push([name, value]);
    } else if (/^(javascript|vbscript)$/.test(schemeOf(value) ?? '')) {
      continue;
    } else if (tag === 'img' && name === 'src') {
      if (/^data:image\//i.test(value)) shown.push([name, value]);
      else {
        shown.push([name, IMAGE_PLACEHOLDER]);
        kept.push([name, value]);
      }
    } else {
      (SHOWN.has(name) ? shown : kept).push([name, value]);
    }
  }
  return kept.length ? [...shown, [KEPT, JSON.stringify(kept)]] : shown;
}

export function keptAttributes(node: NodeLike): Map<string, string> {
  return new Map(JSON.parse(attribute(node, KEPT) ?? '[]') as [string, string][]);
}

/** The element's style with what the editor held back; the original text when the style wasn't edited. */
function mailStyle(current: string | undefined, original: string) {
  const { shown, held } = splitStyle(original);
  if ((current ?? '') === shown) return original;
  return [current?.trim().replace(/;$/, ''), held].filter(Boolean).join('; ');
}

/**
 * The editor's content as mail: a div per line, everything else as it came in. `addedStyle` says what to
 * keep of a style the browser wrote while editing.
 */
export function exportHtml(root: NodeLike, addedStyle: (node: NodeLike) => string = () => ''): string {
  const write = (node: NodeLike): string => {
    if (isText(node)) return escapeHtml(node.nodeValue ?? '');
    if (!isElement(node)) return '';
    const kept = keptAttributes(node);
    const attributes = new Map<string, string>();
    for (const { name, value } of Array.from(node.attributes ?? [])) {
      if (name !== KEPT && name !== 'style' && !kept.has(name)) attributes.set(name, value);
    }
    for (const [name, value] of kept) if (name !== 'style') attributes.set(name, value);
    const current = attribute(node, 'style');
    const original = kept.get('style');
    const style = original !== undefined ? mailStyle(current, original) : current ? addedStyle(node) : '';
    if (style) attributes.set('style', style);
    const content = children(node).map(write).join('');
    let tag = tagOf(node);
    if (tag === 'span' && current && !attributes.size) return content;
    if (tag === 'strike') tag = 's';
    const open = `<${tag}${[...attributes].map(([name, value]) => ` ${name}="${escapeAttribute(value)}"`).join('')}>`;
    return VOID.has(tag) ? open : `${open}${content}</${tag}>`;
  };

  let html = '';
  let line = '';
  const endLine = () => {
    html += line.trim() ? `<div>${line}</div>` : line;
    line = '';
  };
  const isBlock = (node: NodeLike) => isElement(node) && BLOCKS.has(tagOf(node));
  const writeLines = (nodes: NodeLike[]) => {
    for (const node of nodes) {
      const inside = children(node);
      if (tagOf(node) === 'div' && !node.attributes?.length && inside.length > 0 && inside.every(isBlock)) {
        // The browser puts pasted lines and new lists inside the line they started on.
        endLine();
        writeLines(inside);
      } else if (isBlock(node)) {
        endLine();
        html += write(node);
      } else {
        line += write(node);
      }
    }
    endLine();
  };
  writeLines(children(root));
  return html;
}

export interface Caret {
  node: NodeLike;
  offset: number;
}

/** The text as the lines on screen; `before` and `after` are what surrounds the caret, `after` up to its line's end. */
export function plainText(root: NodeLike, { bullets = true, caret }: { bullets?: boolean; caret?: Caret } = {}) {
  const lines: string[] = [];
  let line: string | null = null;
  let bullet = '';
  let at: { line: number; column: number } | null = null;

  const open = () => {
    line ??= bullet;
    bullet = '';
    return line;
  };
  const end = () => {
    if (line !== null) lines.push(line.replace(/ +$/, ''));
    line = null;
  };
  const mark = () => (at = { line: lines.length, column: line?.length ?? 0 });
  const add = (text: string, pre: boolean) => {
    if (pre) {
      text.split('\n').forEach((part, i) => {
        if (i) {
          open();
          end();
        }
        if (part) line = open() + part;
      });
      return;
    }
    text = text.replace(/[ \t\r\n\f]+/g, ' ');
    if (line === null || / $/.test(line)) text = text.replace(/^ /, '');
    if (text) line = open() + text;
  };

  const walk = (node: NodeLike, pre: boolean) => {
    if (isText(node)) {
      const text = node.nodeValue ?? '';
      if (caret?.node === node) {
        add(text.slice(0, caret.offset), pre);
        mark();
        add(text.slice(caret.offset), pre);
      } else {
        add(text, pre);
      }
      return;
    }
    if (!isElement(node)) return;
    const tag = tagOf(node);
    if (tag === 'br') {
      open();
      end();
      return;
    }
    const block = node !== root && BLOCKS.has(tag);
    if (block) end();
    if (tag === 'li' && bullets) bullet = bulletOf(node);
    if ((tag === 'td' || tag === 'th') && line !== null) line = `${line.replace(/ $/, '')}\t`;
    children(node).forEach((child, i) => {
      if (caret?.node === node && caret.offset === i) mark();
      if (tag === 'ol' && tagOf(child) === 'li') ordinals.set(child, ++count(node).value);
      walk(child, pre || tag === 'pre');
    });
    if (caret?.node === node && caret.offset >= node.childNodes.length) mark();
    if (block) end();
  };

  const ordinals = new Map<NodeLike, number>();
  const counts = new Map<NodeLike, { value: number }>();
  const count = (list: NodeLike) => {
    let found = counts.get(list);
    if (!found) counts.set(list, (found = { value: (Number(attribute(list, 'start')) || 1) - 1 }));
    return found;
  };
  const bulletOf = (item: NodeLike) => (ordinals.has(item) ? `${ordinals.get(item)}. ` : '• ');

  walk(root, false);
  end();

  const plain = (text: string) => text.replace(/\u00a0/g, ' ');
  const spot = at as { line: number; column: number } | null;
  const current = spot ? (lines[spot.line] ?? '') : '';
  return {
    text: plain(lines.join('\n')),
    before: spot ? plain([...lines.slice(0, spot.line), current.slice(0, spot.column)].join('\n')) : null,
    after: plain(spot ? current.slice(spot.column) : ''),
  };
}

interface Format {
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  link?: string;
}

function formatOf(node: NodeLike, format: Format): Format {
  const tag = tagOf(node);
  const css = attribute(node, 'style') ?? '';
  const rule = (name: string) => new RegExp(`(?:^|;)\\s*${name}\\s*:\\s*([^;]+)`, 'i').exec(css)?.[1]?.trim().toLowerCase();
  const next = { ...format };
  if (/^(b|strong|h[1-6]|th)$/.test(tag)) next.bold = true;
  if (/^(i|em)$/.test(tag)) next.italic = true;
  if (/^(u|ins)$/.test(tag)) next.underline = true;
  if (/^(s|strike|del)$/.test(tag)) next.strike = true;
  // Google Docs wraps everything in a <b> whose style says normal.
  const weight = rule('font-weight');
  if (weight) next.bold = /^bold/.test(weight) || Number(weight) >= 600;
  const slant = rule('font-style');
  if (slant) next.italic = /italic|oblique/.test(slant);
  const decoration = rule('text-decoration(?:-line)?');
  if (decoration?.includes('underline')) next.underline = true;
  if (decoration?.includes('line-through')) next.strike = true;
  if (tag === 'a') {
    const href = attribute(node, 'href');
    if (href && schemeOf(href) && isSafeLink(href)) next.link = href;
  }
  return next;
}

function formatted(text: string, { bold, italic, underline, strike, link }: Format) {
  let html = escapeHtml(text);
  if (bold) html = `<b>${html}</b>`;
  if (italic) html = `<i>${html}</i>`;
  if (underline && !link) html = `<u>${html}</u>`;
  if (strike) html = `<s>${html}</s>`;
  return link ? `<a href="${escapeAttribute(link)}">${html}</a>` : html;
}

/** Whether a pasted block shows space on this side. Outlook and Mac apps set theirs to none in a style sheet. */
function hasGap(node: NodeLike, side: 'top' | 'bottom'): boolean {
  let gap = /^(p|h[1-6]|blockquote|pre|dl)$/.test(tagOf(node)) && !/(^|\s)(Mso|p\d+(\s|$))/.test(attribute(node, 'class') ?? '');
  for (const [, name, value] of (attribute(node, 'style') ?? '').matchAll(/(?:^|;)\s*(margin(?:-top|-bottom)?)\s*:\s*([^;]+)/gi)) {
    const sides = value!.trim().split(/\s+/);
    const size = /^margin$/i.test(name!) ? (side === 'bottom' ? (sides[2] ?? sides[0]!) : sides[0]!) : name!.toLowerCase().endsWith(side) ? sides[0]! : null;
    if (size) gap = parseFloat(size) >= (/r?em$/i.test(size) ? 0.4 : 6);
  }
  return gap;
}

/** Pasted HTML down to bold, italic, underline, strikethrough, links, lists and lines; empty when it has no text. */
export function pasteHtml(root: NodeLike): string {
  if (!plainText(root, { bullets: false }).text.trim()) return '';

  const content = (nodes: NodeLike[], format: Format, item: boolean): string[] => {
    const parts: string[] = [];
    let line = '';
    let spaced = true;
    // Mail gets a div per line, so space between paragraphs has to be an empty line to be sent.
    let gap = false;
    const end = (html = line) => {
      if (html) {
        if (gap && !item && html !== '<br>' && /<\/div>$/.test(parts.at(-1) ?? '') && parts.at(-1) !== '<div><br></div>') parts.push('<div><br></div>');
        parts.push(item ? html : `<div>${html}</div>`);
        gap = false;
      }
      line = '';
      spaced = true;
    };
    const walk = (node: NodeLike, format: Format, pre: boolean): void => {
      if (isText(node)) {
        const [first = '', ...rest] = pre ? (node.nodeValue ?? '').split('\n') : [(node.nodeValue ?? '').replace(/[ \t\r\n\f]+/g, ' ')];
        const add = (text: string) => {
          if (spaced && !pre) text = text.replace(/^ /, '');
          if (!text) return;
          line += formatted(pre ? text.replace(/\t/g, '    ').replace(/ {2}/g, ' \u00a0') : text, format);
          spaced = / $/.test(text);
        };
        add(first);
        for (const text of rest) {
          end(line || '<br>');
          add(text);
        }
        return;
      }
      if (!isElement(node)) return;
      const tag = tagOf(node);
      if (elementRule(tag) === 'drop') return;
      if (tag === 'br') {
        if (attribute(node, 'class') !== 'Apple-interchange-newline') end(line || '<br>');
        return;
      }
      const inner = formatOf(node, format);
      if (tag === 'ul' || tag === 'ol') {
        end();
        const items = children(node).map((child) => {
          if (isText(child) && !child.nodeValue?.trim()) return '';
          const lines = content(tagOf(child) === 'li' ? children(child) : [child], tagOf(child) === 'li' ? formatOf(child, inner) : inner, true);
          const html = lines.reduce((all, next) => all + (all && !/^<[uo]l>/.test(next) && !/<\/[uo]l>$/.test(all) ? '<br>' : '') + next, '');
          return html ? `<li>${html}</li>` : '';
        });
        if (items.some(Boolean)) parts.push(`<${tag}>${items.join('')}</${tag}>`);
        return;
      }
      const block = BLOCKS.has(tag);
      if (block) {
        end();
        gap ||= hasGap(node, 'top');
      }
      if ((tag === 'td' || tag === 'th') && line) {
        line += ' ';
        spaced = true;
      }
      for (const child of children(node)) walk(child, inner, pre || tag === 'pre');
      if (block) {
        end();
        gap ||= hasGap(node, 'bottom');
      }
    };
    for (const node of nodes) walk(node, format, false);
    end();
    return parts;
  };

  const parts = content(children(root), {}, false);
  // One line joins the text around the caret.
  return parts.length === 1 ? parts[0]!.replace(/^<div>([\s\S]*)<\/div>$/, '$1') : parts.join('');
}
