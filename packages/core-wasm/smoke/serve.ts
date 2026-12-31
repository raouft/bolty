// Static server for the smoke page; localhost is a secure context, which OPFS requires.
const root = new URL('..', import.meta.url).pathname;

Bun.serve({
	port: 4319,
	fetch(request) {
		const file = Bun.file(root + new URL(request.url).pathname);
		return file.exists().then((ok) => (ok ? new Response(file) : new Response('not found', { status: 404 })));
	}
});
