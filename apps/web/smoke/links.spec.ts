import { expect, test, type Page } from '@playwright/test';

const EMAIL = '<p><a href="https://example.com/a?b=1&c=2"><b>Link</b></a></p><p><a href="#end">Jump</a></p><p id="end">End</p>';

const opened = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { smoke: { calls: { method: string; args: unknown[] }[] } }).smoke.calls
      .filter((call) => call.method === 'openBackgroundTab')
      .map((call) => call.args[0]),
  );

test('links open behind the popup on middle-click and ⌘-click only', async ({ page, context }) => {
  await context.route('https://example.com/**', (route) => route.fulfill({ body: 'ok' }));
  await page.goto(`/?email=${encodeURIComponent(EMAIL)}`);
  const body = page.frameLocator('iframe');
  const link = body.getByText('Link');

  await link.click({ button: 'middle' });
  await link.click({ modifiers: ['Meta'] });
  const url = 'https://example.com/a?b=1&c=2';
  await expect.poll(() => opened(page)).toEqual([url, url]);
  await link.click({ button: 'right' });
  await body.getByText('Jump').click({ button: 'middle' });
  expect(context.pages()).toHaveLength(1);

  // A plain click is still the browser's.
  const [tab] = await Promise.all([context.waitForEvent('page'), link.click()]);
  await expect.poll(() => tab.url()).toBe(url);
  expect(await opened(page)).toHaveLength(2);
});

test('hovering a link shows its address', async ({ page }) => {
  const posing = '<p><a href="https://bank.example@evil.example/x">Bank</a></p><p><a href="mailto:a@b.co">Mail</a></p>';
  await page.goto(`/?email=${encodeURIComponent(EMAIL + posing)}`);
  const body = page.frameLocator('iframe[data-email-body]');
  await body.getByText('Link').hover();
  await expect(page.getByText('https://example.com/a?b=1&c=2', { exact: true })).toBeVisible();
  await body.getByText('Bank').hover();
  await expect(page.getByText('https://evil.example/x', { exact: true })).toBeVisible();
  await body.getByText('Mail').hover();
  await expect(page.getByText('mailto:a@b.co', { exact: true })).toBeVisible();
  await body.getByText('Jump').hover();
  await expect(page.getByText(/^(https|mailto):/)).toHaveCount(0);
  await body.getByText('Link').hover();
  await expect(page.getByText(/^https:/)).toBeVisible();
  await page.mouse.move(600, 700);
  await expect(page.getByText(/^https:/)).toHaveCount(0);
});

test('selection keys in an open thread never reach the list behind it', async ({ page }) => {
  await page.goto(`/?email=${encodeURIComponent(EMAIL)}`);
  await expect(page.frameLocator('iframe[data-email-body]').getByText('Jump')).toBeVisible();
  const state = () =>
    page.evaluate(() => ({
      rows: (window as any).smoke.selection.count,
      text: document.querySelector<HTMLIFrameElement>('iframe[data-email-body]')!.contentDocument!.getSelection()!.toString(),
    }));
  await page.evaluate(() => {
    const { ws } = (window as any).smoke;
    ws.workspaceSurface = 'list';
    ws.threads = ['t1', 't2'].map((id) => ({ id, account_id: 'a', from: 'x@example.com', from_parts: { email: 'x@example.com' }, label_ids: [], last_message_at: 1 }));
  });
  await page.keyboard.press('Meta+a');
  expect((await state()).rows).toBe(2);

  await page.evaluate(() => {
    (window as any).smoke.selection.clear();
    (window as any).smoke.ws.workspaceSurface = 'focus';
  });
  for (const key of ['x', 'Shift+X', 'Shift+A', 'Shift+J', 'Alt+a']) await page.keyboard.press(key);
  expect(await state()).toEqual({ rows: 0, text: '' });
  await page.keyboard.press('Meta+a');
  const { rows, text } = await state();
  expect(rows).toBe(0);
  expect(text.split(/\s+/).filter(Boolean)).toEqual(['Link', 'Jump', 'End']);
});
