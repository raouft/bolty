import { expect, test, type Page } from '@playwright/test';

/* eslint-disable @typescript-eslint/no-explicit-any */
const body = (page: Page) => page.getByRole('textbox', { name: 'Message' });
const draft = (page: Page) => page.evaluate(() => (window as any).smoke.draft());
const html = async (page: Page) => (await draft(page)).body_html as string;
const toast = (page: Page) => page.evaluate(() => (window as any).smoke.toast());
const calls = (page: Page, method: string) =>
  page.evaluate((method) => (window as any).smoke.calls.filter((call: any) => call.method === method).map((call: any) => call.args), method);

async function open(page: Page, fields: Record<string, unknown> = {}, query = '') {
  await page.goto(`/${query}`);
  await page.waitForFunction(() => 'smoke' in window);
  await page.evaluate((fields) => (window as any).smoke.open(fields), fields);
  await body(page).waitFor();
}

/** Puts the caret at the end of the first text node holding `text`, or selects `text`. */
const caretAfter = (page: Page, text: string, select = false) =>
  body(page).evaluate(
    (el, { text, select }) => {
      el.focus();
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      while (walker.nextNode()) {
        const at = walker.currentNode.nodeValue!.indexOf(text);
        if (at < 0) continue;
        getSelection()!.setBaseAndExtent(walker.currentNode, select ? at : at + text.length, walker.currentNode, at + text.length);
        return;
      }
      throw new Error(`no ${text}`);
    },
    { text, select },
  );

const paste = (page: Page, data: Record<string, string>, files: { name: string; size: number }[] = []) =>
  body(page).evaluate(
    (el, { data, files }) => {
      const transfer = new DataTransfer();
      for (const [type, value] of Object.entries(data)) transfer.setData(type, value);
      for (const file of files) transfer.items.add(new File([new Uint8Array(file.size)], file.name));
      el.dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }));
    },
    { data, files },
  );

test('typing makes a div per line, with a br for shift+enter', async ({ page }) => {
  await open(page);
  await expect(page.getByText('Write your message…')).toBeVisible();
  await body(page).click();
  await page.keyboard.type('One  two <3');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.type('Three');
  await page.keyboard.press('Shift+Enter');
  await page.keyboard.type('four');
  const { body_html, body_text } = await draft(page);
  expect(body_html).toMatch(/^<div>One(&nbsp; | &nbsp;)two &lt;3<\/div><div><br><\/div><div>Three<br>four<\/div>$/);
  expect(body_text).toBe('One  two <3\n\nThree\nfour');
  await expect(page.getByText('Write your message…')).toHaveCount(0);

  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.press('Backspace');
  await expect(page.getByText('Write your message…')).toBeVisible();
  expect((await draft(page)).body_html).toBe('');
  expect((await draft(page)).body_text).toBe('');
});

test('formats, lists and undo, without running app shortcuts', async ({ page }) => {
  await open(page);
  await body(page).click();
  for (const [key, text] of [['b', 'bold'], ['i', 'italic'], ['u', 'under'], ['Shift+x', 'struck']] as const) {
    await page.keyboard.press(`ControlOrMeta+${key}`);
    await page.keyboard.type(text);
    await page.keyboard.press(`ControlOrMeta+${key}`);
    await page.keyboard.type(' ');
  }
  expect((await html(page)).replace(/&nbsp;/g, ' ')).toBe('<div><b>bold</b> <i>italic</i> <u>under</u> <s>struck</s> </div>');
  await page.keyboard.press('Enter');
  await page.keyboard.press('ControlOrMeta+Shift+Digit8');
  await page.keyboard.type('a');
  await page.keyboard.press('Enter');
  await page.keyboard.type('b');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.press('ControlOrMeta+Shift+Digit7');
  await page.keyboard.type('c');
  expect(await html(page)).toContain('<ul><li>a</li><li>b</li></ul>');
  expect(await html(page)).toContain('<ol><li>c</li></ol>');
  expect(await html(page)).not.toContain('style');
  expect((await draft(page)).body_text).toBe('bold italic under struck \n• a\n• b\n1. c');
  await page.keyboard.press('ControlOrMeta+z');
  expect(await html(page)).not.toContain('<li>c');
  expect(await page.evaluate(() => (window as any).smoke.ws.commandMenuOpen)).toBe(false);
});

test('typed markers start lists, and backspace or undo takes that back', async ({ page }) => {
  await open(page);
  await body(page).click();
  await page.keyboard.type('Hi');
  await page.keyboard.press('Enter');
  await page.keyboard.type('- a');
  await page.keyboard.press('Enter');
  await page.keyboard.type('b');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');
  await page.keyboard.type('1. c');
  expect(await html(page)).toBe('<div>Hi</div><ul><li>a</li><li>b</li></ul><ol><li>c</li></ol>');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Enter');

  for (const key of ['Backspace', 'ControlOrMeta+z']) {
    await page.keyboard.type('- ');
    expect(await body(page).locator('ul').count()).toBe(2);
    await page.keyboard.press(key);
    expect(await body(page).locator('ul').count()).toBe(1);
    await page.keyboard.type('5');
    expect((await draft(page)).body_text).toMatch(/\n- 5$/);
    for (let i = 0; i < 3; i++) await page.keyboard.press('Backspace');
  }
  await page.keyboard.type('a - b 1. c');
  expect(await body(page).locator('li').count()).toBe(3);
});

test('an empty list hides the placeholder', async ({ page }) => {
  await open(page);
  await body(page).click();
  await page.keyboard.type('- ');
  await expect(body(page).locator('li')).toHaveCount(1);
  await expect(page.getByText('Write your message…')).toHaveCount(0);
});

test('tab nests list items and backspace steps them out', async ({ page }) => {
  await open(page);
  await body(page).click();
  await page.keyboard.type('- a');
  await page.keyboard.press('Tab');
  expect(await html(page)).toBe('<ul><li>a</li></ul>');
  await page.keyboard.press('Enter');
  await page.keyboard.type('b');
  await page.keyboard.press('Tab');
  await expect(body(page)).toBeFocused();
  await expect(body(page).locator('ul ul li')).toHaveText('b');
  await page.keyboard.press('Shift+Tab');
  await expect(body(page).locator('ul ul')).toHaveCount(0);
  await expect(body(page).locator('ul > li')).toHaveCount(2);
  await page.keyboard.press('Home');
  await page.keyboard.press('Backspace');
  expect(await html(page)).toBe('<ul><li>a</li></ul><div>b</div>');
  await page.keyboard.press('Tab');
  await expect(body(page)).not.toBeFocused();
});

test('the toolbar formats the selection, shows what is on and keeps the keyboard', async ({ page }) => {
  await open(page, { body_html: '<div>one two</div>' });
  const button = (name: string) => page.getByRole('toolbar').getByRole('button', { name });
  await caretAfter(page, 'two', true);
  for (const [name, tag] of [['Bold', 'b'], ['Italic', 'i'], ['Underline', 'u'], ['Strikethrough', 's']] as const) {
    await button(name).click();
    await expect(button(name)).toHaveAttribute('aria-pressed', 'true');
    expect(await html(page)).toContain(`<${tag}>`);
  }
  await expect(body(page)).toBeFocused();
  await button('Clear formatting').click();
  expect(await html(page)).toBe('<div>one two</div>');
  await expect(button('Bold')).toHaveAttribute('aria-pressed', 'false');

  await button('Bulleted list').click();
  await expect(button('Bulleted list')).toHaveAttribute('aria-pressed', 'true');
  await button('Numbered list').click();
  expect(await html(page)).toBe('<ol><li>one two</li></ol>');
  await button('Numbered list').click();
  expect(await body(page).locator('li').count()).toBe(0);

  await caretAfter(page, 'two', true);
  await button('Link').click();
  await page.getByLabel('Link address').fill('a.test');
  await page.keyboard.press('Enter');
  expect(await html(page)).toContain('<a href="https://a.test">two</a>');

  // From another field, it goes back to the message.
  await page.getByLabel('Subject').click();
  await expect(button('Link')).toHaveAttribute('aria-pressed', 'false');
  await button('Bold').click();
  await expect(body(page)).toBeFocused();
});

test('typed addresses become links', async ({ page }) => {
  await open(page);
  await body(page).click();
  await page.keyboard.type('See https://a.test/x. ok www.b.test');
  await page.keyboard.press('Enter');
  await page.keyboard.type('next');
  expect((await html(page)).replace(/&nbsp;/g, ' ')).toBe(
    '<div>See <a href="https://a.test/x">https://a.test/x</a>. ok <a href="https://www.b.test">www.b.test</a></div><div>next</div>',
  );
});

const RICH = [
  '<style>.x{color:red}</style><p class="fixed x" id="app" style="color: #c00; background: url(https://remote.test/bg.png)" onclick="window.hacked=1">Hello <strong>there</strong></p>',
  '<table border="1" background="https://remote.test/t.png"><tbody><tr><td style="padding:4px">Cell</td></tr></tbody></table>',
  '<img src="https://remote.test/a.png" srcset="https://remote.test/b.png 2x" width="50" alt="Logo" onerror="window.hacked=1">',
  '<div><img src="cid:logo@x"></div><script>window.hacked=1</script><iframe src="https://remote.test/"></iframe>',
  '<a href="javascript:window.hacked=1">bad</a><form action="https://remote.test"><input name="q">kept text</form><svg onload="window.hacked=1"></svg><div>-- <br>Sig</div>',
].join('');

test('a rich body loads safely, stays as it was until edited, and survives edits elsewhere', async ({ page }) => {
  const remote: string[] = [];
  await page.route('https://remote.test/**', (route) => {
    remote.push(route.request().url());
    return route.abort();
  });
  const source = { id: 'm:1', account_id: 'a', message_id: 'm', attachment_id: 'x', filename: 'logo.gif', mime_type: 'image/gif', size: 1, inline: true, content_id: 'logo@x' };
  const attachments = [{ filename: 'logo.gif', mime_type: 'image/gif', size: 1, source }, { filename: 'a.pdf', size: 1 }, { filename: 'b.pdf', size: 1 }];
  await open(page, { body_html: RICH, body_text: 'original', attachments });
  await expect(body(page).locator('img').nth(1)).toHaveAttribute('src', /^blob:/);
  expect(await html(page)).toBe(RICH);

  await expect(page.getByText('logo.gif')).toHaveCount(0);
  await page.getByRole('button', { name: 'Remove attachment' }).first().click();
  expect((await draft(page)).attachments.map((a: any) => a.filename)).toEqual(['logo.gif', 'b.pdf']);

  await caretAfter(page, 'Sig');
  await page.keyboard.type('!');
  const edited = await html(page);
  for (const part of [
    '<style>.x{color:red}</style>',
    'style="color: #c00; background: url(https://remote.test/bg.png)"',
    'class="fixed x"',
    'Hello <strong>there</strong></p>',
    'background="https://remote.test/t.png"',
    '<td style="padding:4px">Cell</td>',
    'src="https://remote.test/a.png"',
    'srcset="https://remote.test/b.png 2x"',
    'src="cid:logo@x"',
    'kept text',
    '<br>Sig!</div>',
  ]) expect(edited).toContain(part);
  expect(edited).not.toMatch(/script|onclick|onerror|onload|iframe|<form|<svg|data-bolty|blob:|data:image/);

  await page.keyboard.press('ControlOrMeta+z');
  expect(await html(page)).toBe(RICH);
  expect((await draft(page)).body_text).toBe('original');
  expect(remote).toEqual([]);
  expect(await page.evaluate(() => (window as any).hacked)).toBeUndefined();
});

test('joining and splitting lines adds no styles', async ({ page }) => {
  await open(page, { body_html: '<p style="color: red">Red</p><div>Plain</div><ul><li>Item</li></ul><div>After</div>' });
  await caretAfter(page, 'Red');
  await page.keyboard.press('Delete');
  await caretAfter(page, 'Item');
  await page.keyboard.press('Delete');
  await page.keyboard.press('Enter');
  const now = await html(page);
  expect(now).not.toMatch(/font|line-height|var\(|background/);
  expect(now).toContain('<p style="color: red">Red');
});

test('links: ⌘K on a selection, editing, removing, and pasting a URL over text', async ({ page }) => {
  await open(page, { body_html: '<div>see docs here</div>' });
  await caretAfter(page, 'docs', true);
  await page.keyboard.press('ControlOrMeta+k');
  const field = page.getByLabel('Link address');
  await expect(field).toBeFocused();
  await field.fill('javascript:alert(1)');
  await field.press('Enter');
  await expect(field).toHaveAttribute('aria-invalid', 'true');
  await field.fill('example.com/a?b=1&c=2');
  await field.press('Enter');
  await expect(body(page)).toBeFocused();
  expect(await html(page)).toBe('<div>see <a href="https://example.com/a?b=1&amp;c=2">docs</a> here</div>');
  expect(await page.evaluate(() => (window as any).smoke.ws.commandMenuOpen)).toBe(false);

  await caretAfter(page, 'do');
  await page.keyboard.press('ControlOrMeta+k');
  await expect(field).toHaveValue('https://example.com/a?b=1&c=2');
  await field.press('Escape');
  expect(await draft(page)).not.toBeNull();
  await caretAfter(page, 'do');
  await page.keyboard.press('ControlOrMeta+k');
  await field.fill('');
  await field.press('Enter');
  expect(await html(page)).toBe('<div>see docs here</div>');

  await caretAfter(page, 'here', true);
  await paste(page, { 'text/plain': 'https://x.test/' });
  expect(await html(page)).toBe('<div>see docs <a href="https://x.test/">here</a></div>');
});

test('paste keeps simple formatting only; plain sources stay text; files attach', async ({ page }) => {
  await open(page);
  await body(page).click();
  await paste(page, {
    'text/plain': 'x',
    'text/html':
      '<b style="font-weight:normal"><p style="color:red;font-family:Arial">One <span style="font-weight:700">two</span></p><ul><li>a</li><li>b<ol><li>c</li></ol></li></ul><img src="https://remote.test/i.png" onerror="window.hacked=1"><p><a href="https://x.test" style="color:blue">link</a> <a href="javascript:1">no</a></p></b>',
  });
  expect(await html(page)).toBe(
    '<div>One <b>two</b></div><ul><li>a</li><li>b<ol><li>c</li></ol></li></ul><div><a href="https://x.test">link</a> no</div>',
  );
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.press('Backspace');
  await paste(page, { 'text/plain': 'x', 'text/html': '<p>One</p><p>Two</p><p style="margin:0">Three</p>' });
  expect(await html(page)).toBe('<div>One</div><div><br></div><div>Two</div><div><br></div><div>Three</div>');
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.press('Backspace');
  await paste(page, { 'text/plain': 'a <b>\n\nc' });
  expect(await html(page)).toBe('<div>a &lt;b&gt;</div><div><br></div><div>c</div>');

  await paste(page, { 'text/plain': 'report.pdf' }, [{ name: 'report.pdf', size: 3 }]);
  await expect(page.getByText('report.pdf')).toBeVisible();
  expect(await html(page)).not.toContain('report');
});

test('⌘⇧V pastes text', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await open(page);
  await page.evaluate(() =>
    navigator.clipboard.write([
      new ClipboardItem({ 'text/html': new Blob(['<b>rich</b>'], { type: 'text/html' }), 'text/plain': new Blob(['rich'], { type: 'text/plain' }) }),
    ]),
  );
  await body(page).click();
  await page.keyboard.press('ControlOrMeta+v');
  await expect.poll(() => html(page)).toBe('<div><b>rich</b></div>');
  // A fresh message: the caret would otherwise stay bold.
  await open(page);
  await body(page).click();
  // Headless Chrome has no paste-as-text command, so the key only announces it here.
  await page.keyboard.press('ControlOrMeta+Shift+v');
  await paste(page, { 'text/html': '<b>rich</b>', 'text/plain': 'rich' });
  expect(await html(page)).toBe('<div>rich</div>');
});

test('drops: outside text is cleaned, files attach', async ({ page }) => {
  await open(page, { body_html: '<div>start</div>' });
  const drop = (data: Record<string, string>, file?: string) =>
    body(page).evaluate(
      (el, { data, file }) => {
        const dataTransfer = new DataTransfer();
        for (const [type, value] of Object.entries(data)) dataTransfer.setData(type, value);
        if (file) dataTransfer.items.add(new File(['x'], file));
        const box = el.firstElementChild!.getBoundingClientRect();
        el.dispatchEvent(new DragEvent('drop', { dataTransfer, bubbles: true, cancelable: true, clientX: box.right - 2, clientY: box.top + 8 }));
      },
      { data, file },
    );
  await drop({ 'text/html': '<i onclick="x">drop</i><img src=x onerror=1>', 'text/plain': 'drop' });
  expect(await html(page)).toBe('<div>start<i>drop</i></div>');
  await drop({}, 'dropped.txt');
  await expect(page.getByText('dropped.txt')).toBeVisible();
});

test('suggestions: tab, a word at a time, and esc without closing', async ({ page }) => {
  await open(page);
  await page.evaluate(() => ((window as any).smoke.fake.ghost = ' you very much'));
  await body(page).click();
  await page.keyboard.type('Thank');
  const ghost = page.locator('[aria-hidden]', { hasText: 'very much' });
  await expect(ghost).toBeVisible();
  const [caret, start] = await page.evaluate(() => {
    const range = getSelection()!.getRangeAt(0).getBoundingClientRect();
    const node = [...document.querySelectorAll('[aria-hidden]')].find((el) => el.textContent?.includes('very much'))!.firstChild!;
    const first = document.createRange();
    first.setStart(node, 0);
    first.setEnd(node, 1);
    const box = first.getBoundingClientRect();
    return [{ x: range.right, y: range.top }, { x: box.left, y: box.top }];
  });
  expect(Math.abs(caret!.x - start!.x)).toBeLessThan(1.5);
  expect(Math.abs(caret!.y - start!.y)).toBeLessThan(1.5);

  await page.evaluate(() => ((window as any).smoke.fake.ghost = ''));
  await page.keyboard.press('Alt+ArrowRight');
  expect((await draft(page)).body_text).toBe('Thank you');
  await expect(ghost).toHaveText('very much');
  await page.keyboard.press('Tab');
  expect((await draft(page)).body_text).toBe('Thank you very much');
  await page.evaluate(() => ((window as any).smoke.fake.ghost = ' indeed'));
  await page.keyboard.type('!');
  await expect(page.getByText('indeed')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByText('indeed')).toHaveCount(0);
  expect(await draft(page)).not.toBeNull();
  await page.keyboard.press('Escape');
  await expect.poll(() => draft(page)).toBeNull();
});

test('composition, right-to-left lines and height', async ({ page }) => {
  await open(page, {}, '?inline');
  await expect(body(page)).toBeFocused();
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Input.imeSetComposition', { text: 'に', selectionStart: 1, selectionEnd: 1 });
  await cdp.send('Input.imeSetComposition', { text: 'にほ', selectionStart: 2, selectionEnd: 2 });
  await cdp.send('Input.insertText', { text: '日本' });
  expect((await draft(page)).body_text).toBe('日本');
  const height = (await body(page).boundingBox())!.height;
  await page.keyboard.press('Enter');
  await page.keyboard.insertText('שלום');
  const sides = await body(page).evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el.lastElementChild!);
    return { text: range.getClientRects()[0]!.right, box: el.getBoundingClientRect().right };
  });
  expect(Math.abs(sides.text - sides.box)).toBeLessThan(2);
  for (let i = 0; i < 12; i++) await page.keyboard.press('Enter');
  expect((await body(page).boundingBox())!.height).toBeGreaterThan(height + 100);
});

test('the page composer stops at the window and scrolls inside', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await open(page, { body_html: '<div>line</div>'.repeat(80) });
  const box = (await body(page).boundingBox())!;
  expect(box.y + box.height).toBeLessThan(600);
  expect(await body(page).evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
  await expect(page.getByRole('button', { name: 'Send', exact: true })).toBeInViewport();
});

test('snippets go in at the caret, or on top', async ({ page }) => {
  await open(page, { body_html: '<div><b>Hi</b></div>', body_text: 'Hi' });
  await page.evaluate(() => (window as any).smoke.insertSnippet('One\nTwo'));
  const now = await draft(page);
  expect(now.body_html).toBe('<div>One</div><div>Two</div><div><b>Hi</b></div>');
  expect(now.body_text).toBe('One\nTwo\nHi');
  await page.keyboard.type('!');
  expect(await html(page)).toBe('<div>One</div><div>Two!</div><div><b>Hi</b></div>');
  await caretAfter(page, 'Hi');
  await page.getByLabel('Subject').focus();
  await page.evaluate(() => (window as any).smoke.insertSnippet(' there'));
  expect(await html(page)).toContain('Hi there');
});

test('sending takes what is still being typed and waits for files', async ({ page }) => {
  await open(page);
  await page.evaluate(() => {
    const { fake } = (window as any).smoke;
    fake.waiting = new Promise<void>((resolve) => ((window as any).release = resolve));
  });
  await page.getByLabel('Subject').fill('Plans');
  await page.locator('input[type=file]').setInputFiles({ name: 'slow.txt', mimeType: 'text/plain', buffer: Buffer.from('x') });
  await page.locator('#composer-to').pressSequentially('jo@example.com');
  await page.keyboard.press('ControlOrMeta+Enter');
  await expect.poll(() => toast(page)).toContain('Sending once');
  expect(await calls(page, 'sendDraft')).toEqual([]);
  await page.evaluate(() => (window as any).release());
  await expect.poll(() => calls(page, 'sendDraft')).toHaveLength(1);
  const [[sent]] = await calls(page, 'sendDraft');
  expect(sent.to).toEqual(['jo@example.com']);
  expect(sent.subject).toBe('Plans');
  expect(sent.attachments.map((a: any) => a.filename)).toEqual(['slow.txt']);
});

test('files stay with their own draft, within the size limit, and failures say so', async ({ page }) => {
  await open(page, { attachments: [{ filename: 'big.zip', mime_type: '', size: 17 * 1024 * 1024 }] });
  const attach = (name: string, size: number) =>
    page.locator('input[type=file]').setInputFiles({ name, mimeType: 'text/plain', buffer: Buffer.alloc(size) });
  await attach('more.zip', 2 * 1024 * 1024);
  await expect.poll(() => toast(page)).toContain('more.zip not attached: Gmail allows about 18 MB');
  await page.evaluate(() => (window as any).smoke.fake.failing.add('addAttachment'));
  await attach('broken.txt', 1);
  await expect.poll(() => toast(page)).toBe('Couldn’t attach broken.txt');

  await page.evaluate(() => {
    const { fake } = (window as any).smoke;
    fake.failing.clear();
    fake.waiting = new Promise<void>((resolve) => ((window as any).release = resolve));
  });
  await attach('late.txt', 1);
  await expect.poll(() => calls(page, 'addAttachment')).toHaveLength(2);
  await page.evaluate(() => (window as any).smoke.open({ id: 'd2' }));
  await page.evaluate(() => (window as any).release());
  await expect.poll(() => toast(page)).toBe('late.txt not attached: the draft was closed');
  expect((await draft(page)).attachments).toEqual([]);
});

test('failed saves, discards and undone sends show why', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await open(page);
  await page.evaluate(() => ['saveDraft', 'deleteDraft', 'cancelSend'].forEach((name) => (window as any).smoke.fake.failing.add(name)));
  await body(page).click();
  await page.keyboard.type('x');
  await expect.poll(() => toast(page)).toBe('Couldn’t save draft: saveDraft failed');
  await page.getByRole('button', { name: 'Discard draft' }).click();
  await expect.poll(() => toast(page)).toBe('Couldn’t discard draft: deleteDraft failed');
  await page.evaluate(() => {
    const { ws, undoSend } = (window as any).smoke;
    ws.undoSendDraftId = 'd1';
    return undoSend();
  });
  expect(await toast(page)).toBe('cancelSend failed');
  expect(errors).toEqual([]);
});
