import init, { Core, recipientParts } from '../pkg/bolty_wasm.js';

const until = async (what, check, ms = 15_000) => {
	const end = Date.now() + ms;
	for (;;) {
		const value = await check();
		if (value) return value;
		if (Date.now() > end) throw new Error(`timed out: ${what}`);
		await new Promise((r) => setTimeout(r, 100));
	}
};

const inbox = (core, query) =>
	core.threads({ account_ids: [], mailbox: 'inbox', filter: {}, query, limit: 50 });

onmessage = async ({ data: step }) => {
	try {
		await init();
		const events = [];
		// Answers like launchWebAuthFlow with Google's implicit-grant redirect.
		const authorize = async (url) => {
			const params = new URL(url).searchParams;
			return `${params.get('redirect_uri')}#access_token=gmail-token&expires_in=3599&state=${params.get('state')}`;
		};
		const core = await Core.open(
			{
				relay_url: 'https://relay.bolty.test',
				google_client_id: 'web-client',
				redirect_uri: 'https://ext.chromiumapp.org/oauth2',
				backfill_target: 0
			},
			(e) => events.push(e.type),
			authorize
		);
		const out = { diagnostics: core.diagnostics(), recipient: recipientParts('Alice <alice@example.com>') };
		if (step === 'connect') {
			out.accountsBefore = await core.accounts();
			out.account = await core.connectAccount();
			out.inbox = await until('inbox hydrated', async () => {
				const page = await inbox(core);
				return page.threads.length === 2 && page;
			});
			out.attachment = await core.addAttachment('n.txt', 'text/plain', new TextEncoder().encode('hi'));
		} else {
			out.inbox = await inbox(core);
			await core.start();
		}
		out.search = await inbox(core, 'from:alice');
		// Nothing sent yet, so nothing to suggest.
		out.completion = (await core.complete({ to: ['Alice <alice@example.com>'], text: 'Thanks for', account_id: 'a', thread_id: 't' })) ?? null;
		// Label counts load alongside the first sync, so they can land after the inbox does.
		out.mailboxes =
			step === 'connect'
				? await until('label counts', async () => {
						const list = await core.mailboxes([]);
						return list.some((m) => m.id === 'inbox' && m.unread_count > 0) && list;
					})
				: await core.mailboxes([]);
		out.accounts = await core.accounts();
		out.events = events;
		postMessage({ ok: true, out });
	} catch (e) {
		postMessage({ ok: false, error: `${e?.name}: ${e?.message}\n${e?.stack ?? ''}` });
	}
};
