import { expect, test } from '@playwright/test';

test('selected alert text wraps inside the HTML email, including preformatted data', async ({ page }) => {
	await page.goto('/smoke/index.html');
	const token = 'long_field_name_'.repeat(12);
	const html = `<table style="width:320px;table-layout:fixed"><tr><td style="overflow:hidden">
		<span style="display:inline-block;background:#eee">finding: ${token}</span>
		<pre>details:\n${token}</pre>
	</td></tr></table>`;
	const email = await page.evaluate(async (html) => {
		const { default: init, renderEmail } = await import('../pkg/bolty_wasm.js');
		await init();
		return renderEmail(html, '', true, { appearance: 'Light', font_base_url: 'https://localhost/' });
	}, html);
	await page.setContent(email.document);
	const selected = await page.locator('td').evaluate((cell) => {
		const selection = window.getSelection()!;
		selection.selectAllChildren(cell);
		const right = cell.getBoundingClientRect().right;
		return {
			text: selection.toString(),
			fits: [...selection.getRangeAt(0).getClientRects()].every((rect) => rect.right <= right + 1)
		};
	});
	expect(selected.text).toContain(`finding: ${token}`);
	expect(selected.text).toContain(`details:\n${token}`);
	expect(selected.fits).toBe(true);
});

test('wide images with explicit height attributes keep their aspect ratio while 1px spacers keep their height', async ({ page }) => {
	await page.setViewportSize({ width: 624, height: 900 });
	await page.goto('/smoke/index.html');
	const photo = `data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="800"></svg>')}`;
	const pixel = `data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"></svg>')}`;
	const html = `<p>Hello</p>
		<img id="photo" src="${photo}" width="1200" height="800" />
		<img id="spacer" src="${pixel}" width="1" height="40" />
		<img id="divider" src="${pixel}" width="600" height="1" />`;
	const email = await page.evaluate(async (html) => {
		const { default: init, renderEmail } = await import('../pkg/bolty_wasm.js');
		await init();
		return renderEmail(html, '', true, { appearance: 'Light', font_base_url: 'https://localhost/' });
	}, html);
	await page.setContent(email.document);
	const boxes = await page.evaluate(() => {
		const rect = (id: string) => {
			const r = document.getElementById(id)!.getBoundingClientRect();
			return { w: Math.round(r.width), h: Math.round(r.height) };
		};
		return { photo: rect('photo'), spacer: rect('spacer'), divider: rect('divider') };
	});
	expect(boxes.photo).toEqual({ w: 624, h: 416 });
	expect(boxes.spacer).toEqual({ w: 1, h: 40 });
	expect(boxes.divider).toEqual({ w: 600, h: 1 });
});
