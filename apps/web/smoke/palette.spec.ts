import { expect, test, type Page } from '@playwright/test';

const field = (page: Page) => page.getByPlaceholder('Type a command');
const active = (page: Page) => page.locator('[data-active]');
const ran = (page: Page) => page.evaluate(() => (window as unknown as { smoke: { ran: string[] } }).smoke.ran);

test.beforeEach(async ({ page }) => {
  await page.goto('/?palette');
  await page.keyboard.press('ControlOrMeta+k');
  await expect(field(page)).toBeFocused();
});

test('opens with a short animation, and runs a command once however fast Enter repeats', async ({ page }) => {
  const durations = () =>
    page.evaluate(() => document.getAnimations().map((animation) => Number(animation.effect!.getTiming().duration)));
  await page.keyboard.press('Escape');
  await expect(field(page)).toHaveCount(0);
  await page.keyboard.press('ControlOrMeta+k');
  await expect.poll(durations).toContain(200);

  await page.keyboard.press('ArrowDown');
  await page.evaluate(() => {
    const input = document.querySelector('input')!;
    for (let i = 0; i < 3; i++) input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
  });
  await expect(field(page)).toHaveCount(0);
  expect(await ran(page)).toEqual(['Archive']);
});

test('reopened while it leaves, it starts over with the keyboard', async ({ page }) => {
  await page.keyboard.type('copy');
  await expect(active(page)).toContainText('Copy message');
  await page.keyboard.press('ControlOrMeta+k');
  await page.keyboard.press('ControlOrMeta+k');
  await expect(field(page)).toHaveValue('');
  await expect(field(page)).toBeFocused();
  await expect(active(page)).toContainText('Reply');
});

test('the highlight follows the arrows and a moving pointer, not a resting one', async ({ page }) => {
  const box = (await page.getByRole('button', { name: 'Go to 3', exact: false }).first().boundingBox())!;
  await page.mouse.move(box.x + 50, box.y + 10);
  await expect(active(page)).toContainText('Go to 3');

  // The list scrolls under the pointer; the arrows keep the highlight, in view.
  for (let i = 0; i < 12; i++) await page.keyboard.press('ArrowDown');
  await expect(active(page)).toContainText('Go to 15');
  await expect(active(page)).toBeInViewport({ ratio: 1 });

  // Back up top, the first row's heading comes along.
  for (let i = 0; i < 20; i++) await page.keyboard.press('ArrowUp');
  await expect(active(page)).toContainText('Reply');
  await expect(page.getByText('On “Lunch”')).toBeInViewport({ ratio: 1 });
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT });
});
