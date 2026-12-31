// Runs the real wasm engine in a Chromium worker: OPFS store, sign-in, sync, list, search, reopen.
// The relay and Gmail are mocked at the network layer; nothing leaves the machine.
import { type BrowserContext, type Route, expect, test } from '@playwright/test';

const ACCOUNT = 'gmail:me@example.com';
const cors = {
	'access-control-allow-origin': '*',
	'access-control-allow-headers': '*',
	'access-control-allow-methods': '*'
};
const b64 = (s: string) => Buffer.from(s).toString('base64url');

const gthread = (id: string, at: number, from: string, subject: string, body: string) => ({
	id,
	historyId: '1',
	messages: [
		{
			id: `${id}-m1`,
			threadId: id,
			labelIds: ['INBOX', 'UNREAD'],
			snippet: body,
			internalDate: String(at),
			payload: {
				mimeType: 'text/plain',
				headers: [
					{ name: 'Subject', value: subject },
					{ name: 'From', value: from },
					{ name: 'To', value: 'me@example.com' },
					{ name: 'Message-ID', value: `<${id}@mail.example.com>` }
				],
				body: { data: b64(body), size: body.length }
			}
		}
	]
});

const THREADS = {
	t1: gthread('t1', 1_700_000_000_000, 'Alice Smith <alice@example.com>', 'Quarterly report', 'numbers attached'),
	t2: gthread('t2', 1_700_000_050_000, 'Bob Jones <bob@example.com>', 'Lunch tomorrow', 'pizza or sushi')
};

function json(route: Route, body: unknown) {
	return route.fulfill({ status: 200, headers: cors, contentType: 'application/json', json: body });
}

function batch(body: string) {
	const ids = [...body.matchAll(/Content-ID: <item-(\d+)>[\s\S]*?GET [^\s?]*\/threads\/([^\s?/]+)/g)];
	const parts = ids.map(
		([, i, id]) =>
			`--batch_resp\r\nContent-Type: application/http\r\nContent-ID: <response-item-${i}>\r\n\r\n` +
			`HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n${JSON.stringify(THREADS[id as keyof typeof THREADS])}\r\n`
	);
	return parts.join('') + '--batch_resp--\r\n';
}

async function mockNetwork(context: BrowserContext) {
	const unexpected: string[] = [];
	await context.route(
		(url) => url.hostname !== 'localhost',
		async (route) => {
			const request = route.request();
			const url = new URL(request.url());
			if (request.method() === 'OPTIONS') return route.fulfill({ status: 204, headers: cors });
			const path = url.pathname;
			if (url.hostname === 'relay.bolty.test') {
				if (path === '/config') return json(route, { gmailTopic: 'projects/p/topics/gmail', vapidPublicKey: null });
				if (path === '/devices') return json(route, { deviceToken: 'dev.secret' });
				if (path === '/devices/current') return route.fulfill({ status: 204, headers: cors });
				if (path === '/events')
					return route.fulfill({ status: 200, headers: cors, contentType: 'text/event-stream', body: 'event: check\ndata: {}\n\n' });
			}
			if (url.hostname === 'www.googleapis.com' && path === '/oauth2/v2/userinfo')
				return json(route, { id: '1', email: 'me@example.com', name: 'Me Myself' });
			if (url.hostname === 'gmail.googleapis.com') {
				const api = '/gmail/v1/users/me';
				if (path === `${api}/labels`)
					return json(route, {
						labels: [
							{ id: 'INBOX', name: 'INBOX', type: 'system' },
							{ id: 'UNREAD', name: 'UNREAD', type: 'system' }
						]
					});
				const label = path.match(/\/labels\/([A-Z_]+)$/);
				if (label)
					return json(route, { id: label[1], name: label[1], type: 'system', threadsUnread: 2, threadsTotal: 2 });
				if (path === `${api}/threads`) return json(route, { threads: [{ id: 't2' }, { id: 't1' }], resultSizeEstimate: 2 });
				if (path === `${api}/profile`) return json(route, { emailAddress: 'me@example.com', historyId: '7' });
				if (path === `${api}/drafts`) return json(route, { resultSizeEstimate: 0 });
				if (path === `${api}/history`) return json(route, { history: [], historyId: '7' });
				if (path === `${api}/watch`) return json(route, { historyId: '7', expiration: '1893456000000' });
				if (path === '/batch/gmail/v1')
					return route.fulfill({
						status: 200,
						headers: cors,
						contentType: 'multipart/mixed; boundary=batch_resp',
						body: batch(request.postData() ?? '')
					});
			}
			unexpected.push(`${request.method()} ${request.url()}`);
			return route.abort();
		}
	);
	return unexpected;
}

type StepResult = { ok: boolean; error?: string; out?: any };

test('engine runs on OPFS in a worker, syncs, and persists across workers', async ({ page, context }) => {
	const unexpected = await mockNetwork(context);
	await page.goto('/smoke/index.html');
	const run = (step: string) => page.evaluate((s) => (window as any).runWorker(s) as Promise<StepResult>, step);

	const first = await run('connect');
	expect(first.error).toBeUndefined();
	const out = first.out;
	expect(out.diagnostics.sqlite_version).toMatch(/^3\./);
	expect(out.recipient.email).toBe('alice@example.com');
	expect(out.accountsBefore).toEqual([]);
	expect(out.account.id).toBe(ACCOUNT);
	expect(out.inbox.threads.map((t: any) => t.id)).toEqual(['t2', 't1']);
	expect(out.search.threads.map((t: any) => t.id)).toEqual(['t1']);
	expect(out.completion).toBeNull();
	expect(out.mailboxes.find((m: any) => m.id === 'inbox')?.unread_count).toBe(2);
	expect(out.attachment).toMatchObject({ filename: 'n.txt', size: 2 });
	expect(out.events).toContain('ThreadsChanged');

	const second = await run('reopen');
	expect(second.error).toBeUndefined();
	expect(second.out.inbox.threads.map((t: any) => t.id)).toEqual(['t2', 't1']);
	expect(second.out.search.threads.map((t: any) => t.id)).toEqual(['t1']);
	expect(second.out.accounts.map((a: any) => a.id)).toEqual([ACCOUNT]);

	expect(unexpected).toEqual([]);
});
