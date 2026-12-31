/** An email's text to test a search against, before it's on screen: without its folded quotes, and with them. */
export interface EmailText {
  text: string;
  all: string;
}

/** Matches in an email on screen. */
export interface EmailMatches {
  count: number;
  /** Where a match is in the window. */
  rect: (index: number) => DOMRect | null;
}

// Without accents, case or invisible characters, so "resume" finds "Résumé".
const fold = (value: string) => value.normalize('NFD').replace(/[\p{M}\p{Cf}]/gu, '').toLowerCase();

/** Without spaces too: an email's markup, not its text, decides where its lines and paragraphs break. */
export const compact = (value: string) => fold(value).replace(/\s+/g, '');

export function emailText(html: string): EmailText {
  const { body } = new DOMParser().parseFromString(html, 'text/html');
  for (const hidden of body.querySelectorAll('style, script, title, summary, [hidden], [style*="display:none"], [style*="display: none"]')) hidden.remove();
  const all = compact(body.textContent ?? '');
  for (const quote of body.querySelectorAll('details.bolty-quote')) quote.remove();
  return { text: compact(body.textContent ?? ''), all };
}

interface VisibleText {
  text: string;
  nodes: Text[];
  starts: number[];
  ends: number[];
}

/** Kept between keystrokes, until what shows changes; null then. */
const cached = new WeakMap<Document, VisibleText | null>();

function visibleText(doc: Document): VisibleText {
  const known = cached.get(doc);
  if (known) return known;
  if (!cached.has(doc)) {
    const forget = () => cached.set(doc, null);
    doc.addEventListener('toggle', forget, true);
    doc.defaultView?.addEventListener('resize', forget);
  }
  const body = doc.body;
  const view = doc.defaultView!;
  const boxes = new Map<Element, { block: Element; visible: boolean }>();
  const boxOf = (element: Element) => {
    let box = boxes.get(element);
    if (!box) {
      let block = element;
      while (block !== body && block.parentElement && /^(inline|contents)$/.test(view.getComputedStyle(block).display)) block = block.parentElement;
      const visible =
        element.checkVisibility({ opacityProperty: true, visibilityProperty: true }) &&
        !element.closest('summary, details:not([open])');
      boxes.set(element, (box = { block, visible }));
    }
    return box;
  };

  // The folded text, and where each of its characters came from.
  let text = '';
  const nodes: Text[] = [];
  const starts: number[] = [];
  const ends: number[] = [];
  const push = (value: string, node: Text, start: number, end: number) => {
    for (const char of value.split('')) {
      if (char === ' ' && (!text || /\s$/.test(text))) continue;
      text += char;
      nodes.push(node);
      starts.push(start);
      ends.push(end);
    }
  };
  let block: Element | null = null;
  let last: Text | null = null;
  const walker = doc.createTreeWalker(body, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.nodeType === 1) {
      if ((node as Element).tagName === 'BR' && last) push(' ', last, last.length, last.length);
      continue;
    }
    const current = node as Text;
    const box = boxOf(current.parentElement!);
    if (!box.visible) continue;
    if (box.block !== block && last) push('\n', last, last.length, last.length);
    block = box.block;
    last = current;
    let offset = 0;
    for (const char of current.data) {
      const end = offset + char.length;
      push(/\s/.test(char) ? ' ' : char < '\x80' ? char.toLowerCase() : fold(char), current, offset, end);
      offset = end;
    }
  }
  const read = { text, nodes, starts, ends };
  cached.set(doc, read);
  return read;
}

/** Finds visible text, also across styling and wrapped lines but not across paragraphs. Mirrors ReaderCache.swift `findBridge`. */
export function findInEmail(doc: Document, query: string, quotes: boolean): Range[] {
  const needle = fold(query).replace(/\s+/g, ' ').trim();
  if (!needle || !doc.body) return [];

  const opened = quotes ? [...doc.querySelectorAll<HTMLDetailsElement>('details.bolty-quote:not([open])')] : [];
  for (const quote of opened) quote.open = true;
  if (opened.length && cached.has(doc)) cached.set(doc, null);
  const { text, nodes, starts, ends } = visibleText(doc);

  const ranges: Range[] = [];
  for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
    const range = doc.createRange();
    const end = at + needle.length - 1;
    range.setStart(nodes[at], starts[at]);
    range.setEnd(nodes[end], ends[end]);
    ranges.push(range);
  }
  for (const quote of opened) {
    if (ranges.some((range) => range.intersectsNode(quote))) continue;
    quote.open = false;
    cached.set(doc, null);
  }
  return ranges;
}

const ALL = 'bolty-find';
const CURRENT = 'bolty-find-current';

/** Marks the matches, the current one more strongly. `colours` are any element whose palette the email's page uses. */
export function markMatches(doc: Document, ranges: readonly Range[], current: number, colours: Element) {
  const view = doc.defaultView as (Window & typeof globalThis) | null;
  if (!view) return;
  if (!ranges.length) {
    view.CSS.highlights.delete(ALL);
    view.CSS.highlights.delete(CURRENT);
    return;
  }
  let style = doc.getElementById(ALL);
  if (!style) {
    style = doc.createElement('style');
    style.id = ALL;
    doc.head.append(style);
  }
  const palette = getComputedStyle(colours);
  style.textContent = `::highlight(${ALL}) { background-color: ${palette.getPropertyValue('--find')}; } ::highlight(${CURRENT}) { background-color: ${palette.getPropertyValue('--find-current')}; }`;
  const rest = new view.Highlight();
  ranges.forEach((range, index) => index !== current && rest.add(range));
  view.CSS.highlights.set(ALL, rest);
  view.CSS.highlights.set(CURRENT, ranges[current] ? new view.Highlight(ranges[current]) : new view.Highlight());
}
