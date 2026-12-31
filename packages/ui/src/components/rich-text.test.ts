import { describe, expect, it } from 'vitest';

import { editorAttributes, elementRule, exportHtml, isSafeLink, KEPT, linkUrl, listMarker, type NodeLike, pastedUrl, pasteHtml, plainText, splitStyle, typedUrl } from './rich-text';

type Child = NodeLike | string;

/** Just enough of a DOM node. */
function h(tag: string, attributes: Record<string, string> | null, ...children: Child[]): NodeLike {
  return {
    nodeType: 1,
    nodeName: tag.toUpperCase(),
    nodeValue: null,
    attributes: Object.entries(attributes ?? {}).map(([name, value]) => ({ name, value })),
    childNodes: children.map((child) => (typeof child === 'string' ? text(child) : child)),
  };
}
const text = (value: string): NodeLike => ({ nodeType: 3, nodeName: '#text', nodeValue: value, childNodes: [] });
const root = (...children: Child[]) => h('div', { role: 'textbox' }, ...children);
const br = () => h('br', null);

/** The element as the editor holds it after loading it from the mail. */
const loaded = (tag: string, attributes: Record<string, string>, ...children: Child[]) =>
  h(tag, Object.fromEntries(editorAttributes(tag, Object.entries(attributes).map(([name, value]) => ({ name, value })))), ...children);

describe('loading mail', () => {
  it('drops what runs or embeds and unwraps what it does not know', () => {
    for (const tag of ['script', 'iframe', 'object', 'svg', 'style', 'link', 'meta']) expect(elementRule(tag)).toBe('drop');
    for (const tag of ['form', 'button', 'o:p']) expect(elementRule(tag)).toBe('unwrap');
    for (const tag of ['table', 'img', 'blockquote', 'font']) expect(elementRule(tag)).toBe('keep');
  });

  it('refuses script links however they are written', () => {
    for (const url of ['javascript:alert(1)', ' JaVa\nScript:alert(1)', '\u0001javascript:x', 'data:text/html,x', 'vbscript:x']) {
      expect(isSafeLink(url)).toBe(false);
    }
    for (const url of ['https://x.test', 'mailto:a@b.c', '#top', '/path']) expect(isSafeLink(url)).toBe(true);
  });

  it('shows no handlers, classes, ids or remote addresses', () => {
    const shown = editorAttributes('img', [
      { name: 'src', value: 'https://x.test/a.png' },
      { name: 'srcset', value: 'https://x.test/b.png 2x' },
      { name: 'onerror', value: 'x' },
      { name: 'class', value: 'fixed' },
      { name: 'id', value: 'app' },
      { name: 'width', value: '50' },
      { name: KEPT, value: '[["onclick","x"]]' },
    ]);
    const names = shown.map(([name]) => name);
    expect(names).toEqual(['src', 'width', KEPT]);
    expect(shown[0]![1]).toMatch(/^data:image\/svg/);
    expect(shown[2]![1]).not.toContain('onclick');
  });

  it('holds back styles that load, even when hidden behind escapes or comments', () => {
    expect(splitStyle('color:red; background: url("a;b") no-repeat; margin:0')).toEqual({
      shown: 'color:red; margin:0',
      held: 'background: url("a;b") no-repeat',
    });
    for (const css of ['background:u\\72l(x)', 'color:red;/*"*/background:url(x)', "a:'\n;background:url(x)", 'background:image-set("x" 1x)']) {
      expect(splitStyle(css).shown).not.toMatch(/x/);
    }
  });
});

describe('exporting', () => {
  it('puts back what the editor did not show', () => {
    const attributes = { style: 'color:red; background:url(x)', class: 'a', title: '"q" & <b>' };
    expect(exportHtml(root(loaded('p', attributes, 'a & b')))).toBe(
      '<p title="&quot;q&quot; &amp; &lt;b&gt;" class="a" style="color:red; background:url(x)">a &amp; b</p>',
    );
    expect(exportHtml(root(h('div', null, loaded('img', { src: 'cid:x', alt: 'A' }))))).toBe('<div><img alt="A" src="cid:x"></div>');
  });

  it('keeps an edited style along with the part held back', () => {
    const node = loaded('span', { style: 'color:red; font-weight:bold; background:url(x)' }, 'a');
    Array.from(node.attributes!).find((a) => a.name === 'style')!.value = 'color: red;';
    expect(exportHtml(root(h('div', null, node)))).toBe('<div><span style="color: red; background:url(x)">a</span></div>');
  });

  it('makes a div per line, lists as lists, and drops styles the browser added', () => {
    const added = h('span', { style: 'font-size: 15px' }, 'joined');
    const nested = h('div', null, h('div', null, 'x'), h('ul', null, h('li', null, 'y')));
    expect(exportHtml(root('bare ', h('strike', null, 'old'), nested, h('div', null, added), h('div', null, br())))).toBe(
      '<div>bare <s>old</s></div><div>x</div><ul><li>y</li></ul><div>joined</div><div><br></div>',
    );
  });
});

describe('plain text', () => {
  it('reads lines as shown', () => {
    const body = root(
      h('div', null, 'One\u00a0 two'),
      h('div', null, br()),
      '\n  ',
      h('div', null, 'a', br(), 'b', br()),
      h('ol', { start: '3' }, h('li', null, 'x'), h('li', null, h('div', null, 'y'))),
      h('table', null, h('tbody', null, h('tr', null, h('td', null, '1'), '\n', h('td', null, '2')))),
      h('pre', null, 'p\n  q'),
    );
    expect(plainText(body).text).toBe('One  two\n\na\nb\n3. x\n4. y\n1\t2\np\n  q');
    expect(plainText(root(h('div', null, br()))).text).toBe('');
  });

  it('finds what is around the caret on its line', () => {
    const typed = text('Hello there');
    const line = h('div', null);
    line.childNodes = [br()];
    const body = root(h('ul', null, h('li', null, 'x')), h('div', null, typed), line, h('div', null, 'next'));
    expect(plainText(body, { bullets: false, caret: { node: typed, offset: 5 } })).toMatchObject({ before: 'x\nHello', after: ' there' });
    expect(plainText(body, { bullets: false, caret: { node: line, offset: 0 } })).toMatchObject({ before: 'x\nHello there\n', after: '' });
  });
});

describe('pasting', () => {
  it('keeps formatting, links, lists and lines only', () => {
    const page = root(
      h('style', null, 'p{}'),
      h('h2', { class: 'x' }, 'Title'),
      h('p', null, h('span', { style: 'font-style:italic;color:red' }, 'it'), ' ', h('u', null, 'un'), ' ', h('del', null, 'gone')),
      h('ul', null, '\n', h('li', null, h('p', null, 'a'), h('p', null, 'b')), h('ul', null, h('li', null, 'c'))),
      h('p', null, h('a', { href: 'https://x.test/?a=1&b="' }, 'link'), h('a', { href: 'javascript:x' }, ' no'), h('img', { src: 'x' })),
    );
    expect(pasteHtml(page)).toBe(
      '<div><b>Title</b></div><div><br></div><div><i>it</i> <u>un</u> <s>gone</s></div><ul><li>a<br>b</li><li><ul><li>c</li></ul></li></ul>' +
        '<div><a href="https://x.test/?a=1&amp;b=&quot;">link</a> no</div>',
    );
  });

  it('keeps the space between paragraphs as an empty line, once', () => {
    const lines = (...nodes: Parameters<typeof root>) => pasteHtml(root(...nodes)).replaceAll('<div><br></div>', '|').replace(/<\/?div>/g, ' ').replace(/ +/g, ' ').trim();
    expect(lines(h('p', null, 'a'), '\n', h('p', null, 'b', br(), 'c'), h('div', null, 'd'), h('div', null, 'e'))).toBe('a | b c | d e');
    expect(lines(h('p', null, 'a'), h('p', null, br()), h('p', null, 'b'))).toBe('a | b');
    expect(lines(h('p', { style: 'margin:0' }, 'a'), h('p', { style: 'margin: 0 0 0 4px' }, 'b'))).toBe('a b');
    expect(lines(h('p', { class: 'MsoNormal' }, 'a'), h('p', { class: 'MsoNormal' }, 'b'))).toBe('a b');
    expect(lines(h('div', { style: 'margin-bottom: 1em' }, 'a'), h('div', null, 'b'))).toBe('a | b');
  });

  it('joins a single line into the text and escapes it', () => {
    expect(pasteHtml(root(h('b', { style: 'font-weight:normal' }, h('p', null, '<script>'))))).toBe('&lt;script&gt;');
    expect(pasteHtml(root(h('img', { src: 'x' })))).toBe('');
  });

  it('recognises links', () => {
    expect(linkUrl('example.com/a')).toBe('https://example.com/a');
    expect(linkUrl('jo@example.com')).toBe('mailto:jo@example.com');
    expect(linkUrl('http://localhost:3000')).toBe('http://localhost:3000');
    for (const input of ['javascript:alert(1)', 'hello', 'two words.com', '']) expect(linkUrl(input)).toBeNull();
    expect(pastedUrl(' https://x.test/a \n')).toBe('https://x.test/a');
    expect(pastedUrl('see https://x.test')).toBeNull();
  });
});

describe('listMarker', () => {
  it('starts a list on a dash, star or 1 with a space, and nothing else', () => {
    expect(['- ', '-\u00a0', '* '].map(listMarker)).toEqual(['bulleted', 'bulleted', 'bulleted']);
    expect(['1. ', '1) '].map(listMarker)).toEqual(['numbered', 'numbered']);
    expect(['-', '-- ', '2. ', 'a - ', '1.5 ', ' '].map(listMarker)).toEqual([null, null, null, null, null, null]);
  });
});

describe('typedUrl', () => {
  it('finds the address before the caret, without the punctuation after it', () => {
    expect(typedUrl('see https://a.test/x?y=1. ')).toEqual({ start: 4, end: 24, url: 'https://a.test/x?y=1' });
    expect(typedUrl('(www.a.test) ')).toEqual({ start: 1, end: 11, url: 'https://www.a.test' });
    expect(typedUrl('https://a.test')).toEqual({ start: 0, end: 14, url: 'https://a.test' });
  });

  it('leaves other text alone', () => {
    for (const text of ['www. ', 'https:// ', 'a.test ', 'xhttps://a.test ', 'https://a.test and ']) expect(typedUrl(text)).toBeNull();
  });
});
