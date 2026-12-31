import { expect, test, type Page } from '@playwright/test';

const message = (id: string, html: string) => ({
  id, thread_id: 't1', account_id: 'a', from: `${id} <${id}@example.com>`, from_parts: { first_name: id, full_name: id, email: `${id}@example.com` },
  to: ['bob@example.com'], cc: [], bcc: [], reply_to: [], subject: 'Lunch', snippet: `snippet ${id}`, body_html: html, body_text: '',
  has_html: true, received_at: 1, unread: false, label_ids: ['INBOX'], attachments: [],
});
const tall = '<p>Filler</p>'.repeat(60);
const quote = (html: string) => `<details class="bolty-quote"><summary>…</summary>${html}</details>`;
const messages = [
  message('m1', `${tall}<p>The bud<b>get</b> is\n   ready</p><style>.budget{}</style>`),
  message('m2', '<p>Nothing here</p>'),
  message('m3', `<p>No budget yet, no BUDGET ever</p>${quote('<p>The budget is ready</p>')}`),
  message('m4', '<p>Meet at the Café</p><p>one</p><p>two</p><p hidden>secret</p>'),
  message('m5', `<p>Done</p>${tall}${quote('<p>Written on Monday</p>')}`),
];

async function open(page: Page) {
  await page.goto('/?reader');
  await page.evaluate((messages) => {
    const { fake, ws, openThread } = (window as any).smoke;
    fake.thread = {
      thread: { id: 't1', account_id: 'a', subject: 'Lunch', label_ids: [], labels: [], unread: false, starred: false },
      messages, open_message_ids: ['m5'], trashed_message_ids: [], header_lines: messages.map(({ id }) => `${id} to Bob`), views: [],
    };
    return openThread(ws, 'a:t1').then(() => (ws.workspaceSurface = 'focus'));
  }, messages);
  await expect(page.locator('article')).toHaveCount(1);
  await expect(page.locator('article').frameLocator('iframe').getByText('Done')).toBeVisible();
}

const bar = (page: Page) => page.locator('[data-find-bar]');
/** The current match's text, and whether it's on screen. */
const current = (page: Page) =>
  page.evaluate(() => {
    for (const iframe of document.querySelectorAll('iframe')) {
      const [range] = (iframe.contentWindow as any)?.CSS.highlights.get('bolty-find-current') ?? [];
      if (!range) continue;
      const top = iframe.getBoundingClientRect().top + range.getBoundingClientRect().top;
      return { text: range.toString(), shown: top > 80 && top < innerHeight - 60 };
    }
    return null;
  });

test('finds text in collapsed emails and moves between matches', async ({ page }) => {
  await open(page);
  await page.keyboard.press('ControlOrMeta+f');
  await expect(bar(page).getByRole('textbox')).toBeFocused();
  await page.keyboard.type('budget');
  await expect(bar(page)).toContainText('1 of 3');
  await expect(page.locator('article')).toHaveCount(3);
  await expect.poll(() => current(page)).toEqual({ text: 'budget', shown: true });

  await page.keyboard.press('Enter');
  await expect(bar(page)).toContainText('2 of 3');
  await expect.poll(() => current(page)).toEqual({ text: 'budget', shown: true });
  await page.keyboard.press('ControlOrMeta+g');
  await expect.poll(() => current(page)).toEqual({ text: 'BUDGET', shown: true });
  await page.keyboard.press('Enter');
  await expect(bar(page)).toContainText('1 of 3');
  await page.keyboard.press('Shift+Enter');
  await expect(bar(page)).toContainText('3 of 3');

  // Emails that no longer match fold again; the ones found stay open once it closes.
  await page.keyboard.press('ControlOrMeta+a');
  await page.keyboard.type('nothing');
  await expect(bar(page)).toContainText('1 of 1');
  await expect(page.locator('article')).toHaveCount(2);
  await page.keyboard.press('Escape');
  await expect(bar(page)).toHaveCount(0);
  await expect(page.locator('article')).toHaveCount(2);
  expect(await current(page)).toBeNull();
  expect(await page.evaluate(() => (window as any).smoke.ws.workspaceSurface)).toBe('focus');
});

test('matches as text reads: wrapped lines and accents, but not hidden text or across paragraphs', async ({ page }) => {
  await open(page);
  await page.keyboard.press('ControlOrMeta+f');
  const field = bar(page).getByRole('textbox');
  for (const [query, status] of [['budget is ready', '1 of 1'], ['cafe', '1 of 1'], ['secret', 'No results'], ['one two', 'No results'], ['  ', '']] as const) {
    await field.fill(query);
    await expect(bar(page).locator('[aria-live]')).toHaveText(status);
  }
});

test('searches folded quotes only for text found nowhere else', async ({ page }) => {
  await open(page);
  // From inside the email too.
  await page.locator('article').frameLocator('iframe').getByText('Done').click();
  await page.keyboard.press('ControlOrMeta+f');
  await expect(bar(page).getByRole('textbox')).toBeFocused();
  await page.keyboard.type('written on');
  await expect(bar(page)).toContainText('1 of 1');
  await expect.poll(() => current(page)).toEqual({ text: 'Written on', shown: true });
  await page.keyboard.press('Escape');
});

test('opens the mail search from the list', async ({ page }) => {
  await open(page);
  await page.evaluate(() => ((window as any).smoke.ws.workspaceSurface = 'inbox'));
  await page.keyboard.press('ControlOrMeta+f');
  await expect(bar(page)).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).smoke.ws.searchOpen)).toBe(true);
});
