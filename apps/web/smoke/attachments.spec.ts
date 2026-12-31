import { expect, test, type Page } from '@playwright/test';

const file = (id: string, filename: string, mime_type: string) => ({
  id, account_id: 'a', message_id: 'm1', filename, mime_type, size: 2048, attachment_id: id, content_id: null, inline: false,
});
const thread = {
  thread: { id: 't1', account_id: 'a', subject: 'Files', label_ids: [], labels: [], unread: false, starred: false },
  messages: [
    {
      id: 'm1', thread_id: 't1', account_id: 'a', from: 'Bob <bob@example.com>', from_parts: { first_name: 'Bob', full_name: 'Bob', email: 'bob@example.com' },
      to: ['me@example.com'], cc: [], bcc: [], reply_to: [], subject: 'Files', snippet: '', body_html: '<div>Hi</div>', body_text: 'Hi',
      has_html: true, received_at: 1, unread: false, label_ids: ['INBOX'],
      attachments: [file('f1', 'photo.gif', 'image/gif'), file('f2', 'page.html', 'text/html'), file('f3', 'deck.pptx', 'application/octet-stream')],
    },
  ],
  open_message_ids: ['m1'], trashed_message_ids: [], header_lines: ['Bob to me'], views: [],
};

/* eslint-disable @typescript-eslint/no-explicit-any */
const open = async (page: Page) => {
  await page.goto('/?reader');
  await page.evaluate((thread) => {
    const { fake, ws, openThread } = (window as any).smoke;
    fake.thread = thread;
    fake.files = { f2: '<script>window.ran = true</script><b>Hello</b>' };
    return openThread(ws, 'a:t1');
  }, thread);
};
const dialog = (page: Page) => page.getByRole('dialog');

test('a file opens over the thread, and only the preview takes the keys', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: /^photo\.gif/ }).click();
  await expect(dialog(page).getByRole('img', { name: 'photo.gif' })).toBeVisible();
  await expect(dialog(page).getByText('1 of 3')).toBeVisible();

  // HTML shows as source and never runs.
  await page.keyboard.press('ArrowRight');
  await expect(dialog(page).getByText('<b>Hello</b>')).toBeVisible();
  expect(await page.evaluate(() => (window as any).ran)).toBeUndefined();

  await page.keyboard.press('ArrowRight');
  await expect(dialog(page).getByText('No preview for this file.')).toBeVisible();
  await page.keyboard.press('ArrowRight');
  await expect(dialog(page).getByText('3 of 3')).toBeVisible();

  await page.keyboard.press('e');
  await page.keyboard.press('ControlOrMeta+k');
  expect(await page.evaluate(() => (window as any).smoke.calls.some((call: any) => call.method === 'perform'))).toBe(false);
  expect(await page.evaluate(() => (window as any).smoke.ws.commandMenuOpen)).toBe(false);

  await page.keyboard.press('Escape');
  await expect(dialog(page)).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).smoke.ws.workspaceSurface)).toBe('focus');
  await expect(page.getByRole('button', { name: /^photo\.gif/ })).toBeFocused();
});

test('files download from the thread and from the preview, and a failed load says so', async ({ page }) => {
  await open(page);
  let download = page.waitForEvent('download');
  await page.getByRole('button', { name: 'Download photo.gif' }).click();
  expect((await download).suggestedFilename()).toBe('photo.gif');
  await expect(dialog(page)).toHaveCount(0);

  await page.getByRole('button', { name: /^page\.html/ }).click();
  download = page.waitForEvent('download');
  await dialog(page).getByRole('button', { name: 'Download' }).click();
  expect((await download).suggestedFilename()).toBe('page.html');
  await page.mouse.click(5, 5);
  await expect(dialog(page)).toHaveCount(0);

  await page.evaluate(() => (window as any).smoke.fake.failing.add('attachment'));
  await page.getByRole('button', { name: /^photo\.gif/ }).click();
  await expect(dialog(page).getByText('Couldn’t load this file.')).toBeVisible();
});
