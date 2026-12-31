import { expect, test, type Page } from '@playwright/test';

const message = (id: string, body: string, labels: string[]) => ({
  id, thread_id: 't1', account_id: 'a', from: 'Me <me@example.com>', from_parts: { first_name: 'Me', full_name: 'Me', email: 'me@example.com' },
  to: ['bob@example.com'], cc: [], bcc: [], reply_to: [], subject: 'Lunch', snippet: body, body_html: `<div>${body}</div>`, body_text: body,
  has_html: true, received_at: 1, unread: false, label_ids: labels, attachments: [],
});
const detail = (...messages: ReturnType<typeof message>[]) => ({
  thread: { id: 't1', account_id: 'a', subject: 'Lunch', label_ids: [], labels: [], unread: false, starred: false },
  messages, open_message_ids: [messages.at(-1)!.id], trashed_message_ids: [], header_lines: messages.map(() => 'Me to Bob'), views: [],
});
const first = message('m1', '<p>Long</p>'.repeat(60), ['INBOX']);

const set = (page: Page, thread: unknown, reload = false) =>
  page.evaluate(([thread, reload]) => {
    const { fake, ws, reloadOpenThread } = (window as any).smoke;
    fake.thread = thread;
    if (reload) return reloadOpenThread(ws);
  }, [thread, reload] as const);

test('a sent reply takes its composer’s place, goes back on undo, and stays put once sent', async ({ page }) => {
  await page.goto('/?reader&inline');
  await set(page, detail(first));
  await page.evaluate(() => {
    const { ws, openThread, open } = (window as any).smoke;
    return openThread(ws, 'a:t1').then(() => {
      open({ thread_id: 't1', to: ['bob@example.com'], body_html: '<div>On my way</div>', body_text: 'On my way' });
      ws.workspaceSurface = 'focus';
    });
  });
  const send = page.getByRole('button', { name: /^Send/ }).first();
  await send.scrollIntoViewIfNeeded();

  const sending = detail(first, message('d1', 'On my way', ['SENDING']));
  await set(page, sending);
  await send.click();
  const reply = page.locator('article[data-newest]');
  await expect(reply.getByText('Sending…')).toBeVisible();
  await expect(reply.frameLocator('iframe').getByText('On my way')).toBeInViewport();
  await expect(send).toHaveCount(0);

  // Undo: the composer is back and the reply gone, never both.
  await set(page, detail(first));
  await page.evaluate(() => (window as any).smoke.undoSend());
  await expect(send).toBeVisible();
  await expect(page.getByText('Sending…')).toHaveCount(0);

  await set(page, sending);
  await send.click();
  await expect(reply.getByText('Sending…')).toBeVisible();
  await expect(reply.frameLocator('iframe').getByText('On my way')).toBeInViewport();
  await reply.evaluate((element) => (element.dataset.kept = ''));
  const top = () => reply.evaluate((element) => element.getBoundingClientRect().top);
  const before = await top();
  await set(page, detail(first, message('m2', 'On my way', ['SENT'])), true);
  await expect(page.getByText('Sending…')).toHaveCount(0);
  await expect(page.locator('article[data-kept]')).toHaveCount(1);
  expect(await top()).toBe(before);
});

test('selected header text copies itself and leaves the message open', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.goto('/?reader');
  await set(page, { ...detail(message('m1', 'One', []), message('m2', 'Two', [])), open_message_ids: ['m1', 'm2'] });
  await page.evaluate(async () => {
    const { ws, openThread } = (window as any).smoke;
    await openThread(ws, 'a:t1');
    ws.workspaceSurface = 'focus';
  });
  const older = page.locator('article').first();
  const name = older.getByText('Me to Bob');
  const copied = () => page.evaluate(() => (window as any).smoke.calls.filter((call: { method: string }) => call.method === 'copyThread').length);

  // The text narrows when the app's font replaces the fallback.
  await name.evaluate(() => document.fonts.ready.then(() => undefined));
  const box = (await name.boundingBox())!;
  await page.mouse.move(box.x + 1, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width - 1, box.y + box.height / 2, { steps: 5 });
  await page.mouse.up();
  await page.keyboard.press('Meta+c');
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('Me to Bob');
  expect(await copied()).toBe(0);
  await expect(older.locator('iframe')).toBeVisible();

  // With nothing selected, ⌘C copies the message and a click collapses it.
  await page.evaluate(() => getSelection()!.removeAllRanges());
  await page.keyboard.press('Meta+c');
  await expect.poll(copied).toBe(1);
  await name.click();
  await expect(page.locator('iframe[data-email-body]')).toHaveCount(1);
});

test('hovering the view indicator lists every view', async ({ page }) => {
  const times = [9, 5, 1].map((minute) => new Date(new Date().getFullYear(), 0, 5, 12, minute).getTime());
  const views = [{ message_id: 'm1', count: 3, first_at: times[2], last_at: times[0], times }];
  await page.goto('/?reader');
  await set(page, { ...detail(message('m1', 'One', ['SENT'])), views });
  await page.evaluate(() => (window as any).smoke.openThread((window as any).smoke.ws, 'a:t1'));
  await page.getByText('Viewed').hover();
  const tip = page.getByRole('tooltip');
  await expect(tip).toBeVisible();
  const lines = (await tip.innerText()).split('\n');
  expect(lines[0]).toBe('Viewed 3 times');
  expect(lines.slice(1).map((line) => /12:\d\d/.exec(line)?.[0])).toEqual(['12:09', '12:05', '12:01']);
});

test('O then G opens the thread in Gmail, and G still starts its own shortcuts', async ({ page }) => {
  await page.goto('/?reader');
  await set(page, detail(first));
  await page.evaluate(() => {
    const { ws, openThread } = (window as any).smoke;
    (window as any).opened = [];
    window.open = (url) => ((window as any).opened.push(url), null);
    return openThread(ws, 'a:t1').then(() => (ws.workspaceSurface = 'focus'));
  });
  const opened = () => page.evaluate(() => (window as any).opened);
  await page.keyboard.press('g');
  await page.keyboard.press('g');
  expect(await opened()).toEqual([]);
  await page.keyboard.press('o');
  await page.keyboard.press('g');
  expect(await opened()).toEqual(['https://mail.google.com/mail/?authuser=me%40example.com#all/t1']);
});
