<script lang="ts">
	import { onMount, untrack } from "svelte";
	import { recordPerformanceMetric } from "../performance";
	import { startFrameDocumentMeasurement } from "./email-frame-lifecycle";

	import { core, type Attachment, type RenderedEmail } from "../core";
	import { findInEmail, markMatches, type EmailMatches } from "./find-in-email";
	import { resolveInlineImages } from "./inline-images";
	import { getUiPlatform } from "../platform";

	type RenderMode = "html" | "plain";
	type Appearance = "light" | "dark";
	type FrameStatus = "visible" | "pending";

	interface EmailBodyFrameEntry {
		id: number;
		key: string;
		srcdoc: string;
		height: number;
		status: FrameStatus;
		createdAt: number;
	}

	// Remembers measured heights across navigation so revisited emails render
	// at full height immediately instead of starting small and expanding.
	const heightCache = new Map<string, number>();
	const HEIGHT_CACHE_LIMIT = 200;
	const INITIAL_IFRAME_HEIGHT = 240;
	const MIN_UNMEASURED_HTML_HEIGHT = 520;
	const MAX_UNMEASURED_HTML_HEIGHT = 900;
	const UNMEASURED_HEIGHT_VIEWPORT_RATIO = 0.72;

	function getUncachedInitialHeight(minimum: number, plain: boolean, previousHeight: number) {
		const boundedPreviousHeight = Math.min(
			Math.max(previousHeight, minimum),
			MAX_UNMEASURED_HTML_HEIGHT
		);

		if (plain) {
			return boundedPreviousHeight;
		}

		const viewportHeight =
			typeof window === "undefined"
				? MIN_UNMEASURED_HTML_HEIGHT
				: Math.round(window.innerHeight * UNMEASURED_HEIGHT_VIEWPORT_RATIO);
		const viewportInitialHeight = Math.min(
			Math.max(viewportHeight, MIN_UNMEASURED_HTML_HEIGHT),
			MAX_UNMEASURED_HTML_HEIGHT
		);

		return Math.max(boundedPreviousHeight, viewportInitialHeight);
	}

	function contentKey(value: string) {
		let hash = 5381;
		for (let i = 0; i < value.length; i++) {
			hash = ((hash << 5) + hash + value.charCodeAt(i)) | 0;
		}
		return `${value.length}:${hash}`;
	}

	function rememberHeight(key: string, height: number) {
		if (heightCache.size >= HEIGHT_CACHE_LIMIT && !heightCache.has(key)) {
			const oldest = heightCache.keys().next().value;
			if (oldest !== undefined) {
				heightCache.delete(oldest);
			}
		}
		heightCache.set(key, height);
	}

	let {
		html = "",
		text = "",
		mode = "html",
		appearance = "light",
		title = "Email message body",
		accountId = null,
		messageId = null,
		threadId = null,
		attachments = [],
		oncanvas,
		blockTrackers = true,
		ontrackers,
		onmailto,
		onhoverlink,
		find = null,
		onfind,
	}: {
		html?: string;
		text?: string;
		mode?: RenderMode;
		appearance?: Appearance;
		title?: string;
		accountId?: string | null;
		messageId?: string | null;
		threadId?: string | null;
		/** The message's attachments, for `cid:` images. */
		attachments?: readonly Attachment[];
		/** The page colour the email renders on, so the surrounding card can match it. */
		oncanvas?: (canvas: "light" | "dark") => void;
		blockTrackers?: boolean;
		/** The services whose tracking images were removed. */
		ontrackers?: (names: string[]) => void;
		/** Takes `mailto:` links; without it they open in the system's mail app. */
		onmailto?: (url: string) => void;
		/** Reports the address of the link under the pointer, and "" once it leaves. */
		onhoverlink?: (url: string) => void;
		/** Text to mark, in folded quotes too if `quotes`, and which match is current. */
		find?: { query: string; quotes: boolean; current: number } | null;
		/** Reports the matches, and null once they're gone. */
		onfind?: (matches: EmailMatches | null) => void;
	} = $props();

	let rendered = $state<RenderedEmail | null>(null);
	const srcdoc = $derived(rendered?.document ?? "");
	const isPlain = $derived(rendered?.plain ?? !html.trim());
	const minHeight = 60;

	let lastKnownIframeHeight = INITIAL_IFRAME_HEIGHT;
	let nextFrameId = 0;
	const frameElements = new Map<number, HTMLIFrameElement>();
	const loadReported = new WeakSet<Document>();

	function getFrameInitialHeight(key: string) {
		return heightCache.get(key) ?? getUncachedInitialHeight(minHeight, isPlain, lastKnownIframeHeight);
	}

	function createFrame(
		status: FrameStatus,
		key: string,
		nextSrcdoc: string,
		height: number
	): EmailBodyFrameEntry {
		nextFrameId += 1;
		return {
			id: nextFrameId,
			key,
			srcdoc: nextSrcdoc,
			height,
			status,
			createdAt: performance.now(),
		};
	}

	$effect(() => {
		const request = {
			html,
			text,
			hasHtml: mode === "html" && Boolean(html.trim()),
			options: { appearance: appearance === "dark" ? ("Dark" as const) : ("Light" as const), font_base_url: getUiPlatform().fontBaseUrl, block_trackers: blockTrackers },
		};
		let stale = false;
		void core
			.renderEmail(request.html, request.text, request.hasHtml, request.options)
			.then((next) => {
				if (stale) return;
				rendered = next;
				oncanvas?.(next.canvas === "Light" ? "light" : "dark");
				ontrackers?.(next.trackers ?? []);
				if (!request.hasHtml || !next.document.includes("cid:")) return;
				void resolveInlineImages(next.document, attachments).then((document) => {
					if (!stale && document) rendered = { ...next, document };
				});
			});
		return () => {
			stale = true;
		};
	});

	const srcdocKey = $derived(contentKey(srcdoc));
	let iframeHeight = $state(INITIAL_IFRAME_HEIGHT);
	let frames = $state<EmailBodyFrameEntry[]>([]);

	// Load new content in a hidden frame first so the visible frame never
	// flashes through the iframe's blank srcdoc paint.
	$effect.pre(() => {
		if (!srcdoc) {
			return;
		}

		const visibleFrame = frames.find((frame) => frame.status === "visible");
		const pendingFrame = frames.find((frame) => frame.status === "pending");

		if (visibleFrame?.key === srcdocKey) {
			if (frames.length !== 1 || frames[0]?.id !== visibleFrame.id) {
				frames = [visibleFrame];
			}
			return;
		}

		if (pendingFrame?.key === srcdocKey) {
			return;
		}

		const nextInitialHeight = getFrameInitialHeight(srcdocKey);
		const nextFrame = createFrame(
			visibleFrame ? "pending" : "visible",
			srcdocKey,
			srcdoc,
			nextInitialHeight
		);

		if (!visibleFrame) {
			lastKnownIframeHeight = nextInitialHeight;
			iframeHeight = nextInitialHeight;
		}
		frames = visibleFrame ? [visibleFrame, nextFrame] : [nextFrame];
	});

	// The visible email; replaced once everything in it has loaded, so a search covers all of it.
	let page = $state.raw<{ doc: Document; iframe: HTMLIFrameElement } | null>(null);
	let matches = $state.raw<Range[]>([]);
	const findQuery = $derived(find?.query ?? "");
	const findQuotes = $derived(find?.quotes ?? false);
	const findCurrent = $derived(find?.current ?? -1);

	function showPage(frameId: number) {
		const iframe = frameElements.get(frameId);
		const visible = frames.some((frame) => frame.id === frameId && frame.status === "visible");
		if (visible && iframe?.contentDocument) page = { doc: iframe.contentDocument, iframe };
	}

	$effect(() => {
		if (!page || !findQuery) return;
		const { doc, iframe } = page;
		const found = findInEmail(doc, findQuery, findQuotes);
		matches = found;
		untrack(() =>
			onfind?.({
				count: found.length,
				rect: (index) => {
					const rect = found[index]?.getBoundingClientRect();
					const frame = iframe.getBoundingClientRect();
					return rect ? new DOMRect(frame.x + rect.x, frame.y + rect.y, rect.width, rect.height) : null;
				},
			}),
		);
		return () => {
			matches = [];
			markMatches(doc, [], -1, iframe);
			onfind?.(null);
		};
	});

	$effect(() => {
		if (page && matches.length) markMatches(page.doc, matches, findCurrent, page.iframe);
	});

	function registerFrame(node: HTMLIFrameElement, frameId: number) {
		frameElements.set(frameId, node);
		const stopMeasurement = startFrameDocumentMeasurement({
			getDocument: () => node.contentDocument,
			measure: () => {
				const height = updateFrameHeight(frameId);
				if (height !== null) {
					promotePendingFrame(frameId, height);
				}
				if (node.contentDocument !== page?.doc) showPage(frameId);
			},
		});

		return {
			destroy() {
				stopMeasurement();
				if (frameElements.get(frameId) === node) {
					frameElements.delete(frameId);
				}
			},
		};
	}

	// Fixed-width emails wider than the pane are laid out at their own width and scaled down to
	// fit, like Gmail and Superhuman. The widest element counts even where the email clips it,
	// but not content hidden in a folded quote.
	// Mirrors ReaderCache.swift `fitAndMeasure`.
	function fitToWidth(doc: Document) {
		const body = doc.body;
		if (!body) return 1;
		body.style.transform = "";
		body.style.width = "";
		body.style.boxSizing = "";
		delete body.dataset.boltyWrap;
		for (const img of Array.from(doc.images)) {
			if (img.dataset.boltyOrigHeight !== undefined) {
				if (img.dataset.boltyOrigHeight) {
					img.style.setProperty("height", img.dataset.boltyOrigHeight, img.dataset.boltyOrigHeightPrio || "");
				} else {
					img.style.removeProperty("height");
				}
				if (img.dataset.boltyOrigMinHeight) {
					img.style.setProperty("min-height", img.dataset.boltyOrigMinHeight, img.dataset.boltyOrigMinHeightPrio || "");
				} else {
					img.style.removeProperty("min-height");
				}
				delete img.dataset.boltyOrigHeight;
				delete img.dataset.boltyOrigHeightPrio;
				delete img.dataset.boltyOrigMinHeight;
				delete img.dataset.boltyOrigMinHeightPrio;
			}
		}
		const available = doc.documentElement.clientWidth;
		// Widths include the body's own right padding, so centred emails stay centred once scaled.
		const padRight = parseFloat(getComputedStyle(body).paddingRight) || 0;
		// WebKit misplaces the box of an inline wrapped around blocks (a link around a centred logo),
		// so those count only through their children.
		const wrapsBlocks = (element: Element) =>
			getComputedStyle(element).display === "inline" &&
			Array.from(element.children).some((child) => !/^(inline|none|contents)/.test(getComputedStyle(child).display));
		const widest = () => {
			const left = body.getBoundingClientRect().left;
			let width = body.scrollWidth;
			for (const element of Array.from(body.getElementsByTagName("*"))) {
				if (!element.checkVisibility()) continue;
				const right = element.getBoundingClientRect().right - left + padRight;
				if (right > width && !wrapsBlocks(element)) width = right;
			}
			return Math.ceil(width);
		};
		let natural = widest();
		if (natural > available + 1) {
			body.dataset.boltyWrap = "";
			natural = widest();
		}
		const scaled = natural > available + 1;
		// Important, since templates pin `body { transform: scale(1) !important }` and widths.
		const set = (property: string, value: string) => body.style.setProperty(property, value, "important");
		if (scaled) {
			set("box-sizing", "border-box");
			set("width", `${natural}px`);
			// Not laid out again at this: padded 100% widths would outgrow every width given.
			natural = Math.max(natural, widest());
		}
		// Restore proportional height for images stretched vertically by a fixed CSS height
		// (whether clamped by `max-width: 100%`, `width: 100%`, or a sender container).
		for (const img of Array.from(doc.images)) {
			if (!img.complete || img.naturalWidth <= 2 || img.naturalHeight <= 2) continue;
			const cs = getComputedStyle(img);
			if (cs.objectFit && cs.objectFit !== "fill") continue;
			const rect = img.getBoundingClientRect();
			if (rect.width <= 2 || rect.height <= 4) continue;
			const expected = rect.width * (img.naturalHeight / img.naturalWidth);
			if (rect.height <= expected * 1.05) continue;
			let shouldFix = rect.width > 100 || rect.height > 100;
			if (!shouldFix) {
				const prevMax = img.style.getPropertyValue("max-width");
				const prevMaxPrio = img.style.getPropertyPriority("max-width");
				img.style.setProperty("max-width", "none", "important");
				shouldFix = img.getBoundingClientRect().width > rect.width + 1;
				if (prevMax) img.style.setProperty("max-width", prevMax, prevMaxPrio);
				else img.style.removeProperty("max-width");
			}
			if (!shouldFix) continue;
			img.dataset.boltyOrigHeight = img.style.getPropertyValue("height");
			img.dataset.boltyOrigHeightPrio = img.style.getPropertyPriority("height");
			img.dataset.boltyOrigMinHeight = img.style.getPropertyValue("min-height");
			img.dataset.boltyOrigMinHeightPrio = img.style.getPropertyPriority("min-height");
			img.style.setProperty("height", "auto", "important");
			img.style.setProperty("min-height", "0", "important");
		}
		if (!scaled) return 1;
		const scale = available / natural;
		set("transform-origin", "0 0");
		set("transform", `scale(${scale})`);
		return scale;
	}

	function updateFrameHeight(frameId: number) {
		const measurementStartedAt = performance.now();
		const frame = frames.find((entry) => entry.id === frameId);
		const iframe = frameElements.get(frameId);
		const doc = iframe?.contentDocument;

		if (!frame || !doc) {
			return null;
		}

		const scale = fitToWidth(doc);
		// body, not documentElement: the latter never reports less than the frame, so it can't shrink.
		// It leaves out its own margin, which the sender's first element can also push down.
		const top = Math.max(0, (doc.body?.getBoundingClientRect().top ?? 0) + (doc.defaultView?.scrollY ?? 0));
		const measured = Math.max(Math.ceil(top + (doc.body?.scrollHeight ?? 0) * scale), minHeight);

		// While images still loading, only grow — prevents shrink/expand
		// flicker between cached height and pre-image layout height.
		const imagesPending = Array.from(doc.images ?? []).some((image) => !image.complete);
		const nextHeight = imagesPending ? Math.max(measured, frame.height) : measured;

		if (nextHeight !== frame.height) {
			frames = frames.map((entry) =>
				entry.id === frameId ? { ...entry, height: nextHeight } : entry
			);
		}

		if (frame.status === "visible" && nextHeight !== iframeHeight) {
			lastKnownIframeHeight = nextHeight;
			iframeHeight = nextHeight;
		}

		rememberHeight(frame.key, nextHeight);
		const measurementMs = performance.now() - measurementStartedAt;
		if (measurementMs >= 16) {
			recordPerformanceMetric(
				"email-frame-measure-slow",
				{
					measurementMs: Math.round(measurementMs * 10) / 10,
					height: nextHeight,
					domNodes: doc.getElementsByTagName("*").length,
					images: doc.images.length,
					messageId,
					threadId,
				},
				accountId,
			);
		}
		return nextHeight;
	}

	function promotePendingFrame(frameId: number, height: number) {
		const frame = frames.find((entry) => entry.id === frameId);

		if (!frame || frame.status !== "pending" || frame.key !== srcdocKey) {
			return;
		}

		lastKnownIframeHeight = height;
		iframeHeight = height;
		frames = [{ ...frame, height, status: "visible" }];
	}

	function updateVisibleFrameHeight() {
		const visibleFrame = frames.find((frame) => frame.status === "visible");
		if (visibleFrame) {
			updateFrameHeight(visibleFrame.id);
		}
	}

	// Clicking email content focuses the iframe document, so app-level shortcut
	// listeners (Esc, j, k, …) stop receiving keys. The iframe is same-origin
	// (srcdoc + allow-same-origin), so we listen inside it and re-dispatch onto
	// the parent document, where both document- and window-level handlers fire.
	function forwardKeyEvent(event: KeyboardEvent) {
		const target = event.target as HTMLElement | null;
		if (
			target &&
			(target.isContentEditable || /^(input|textarea|select)$/i.test(target.tagName))
		) {
			return; // Don't hijack typing in form fields inside the email.
		}

		// Keep native select-all, and copy of selected text; with nothing selected, ⌘C copies the message.
		if ((event.metaKey || event.ctrlKey) && !event.altKey && /^[ac]$/i.test(event.key)) {
			const selected = (event.view?.getSelection()?.toString() ?? "").trim() !== "";
			if (event.key.toLowerCase() === "a" || selected) return;
		}

		const forwarded = new KeyboardEvent(event.type, event);
		document.dispatchEvent(forwarded);
		if (forwarded.defaultPrevented) {
			event.preventDefault();
		}
	}

	// The frame has no scrollbar of its own, so a link within the email scrolls the reader (macOS: `bodyBridge`).
	function handleLink(event: MouseEvent) {
		if (event.button > 1) return; // `auxclick` also reports the right button.
		const link = (event.target as Element | null)?.closest?.("a[href], area[href]");
		const href = link?.getAttribute("href")?.trim() ?? "";
		if (href.startsWith("#")) {
			event.preventDefault();
			const name = CSS.escape(decodeFragment(href.slice(1)));
			const target = name && link?.ownerDocument.querySelector(`#${name}, a[name="${name}"]`);
			if (target) target.scrollIntoView({ block: "start" });
		} else if (onmailto && /^mailto:/i.test(href)) {
			event.preventDefault();
			onmailto(href);
		} else if (link && opensBehind(event)) {
			const { openBackgroundTab } = getUiPlatform();
			const url = (link as HTMLAnchorElement).href;
			if (!openBackgroundTab || !/^https?:/i.test(url)) return;
			event.preventDefault();
			openBackgroundTab(url);
		}
	}

	// Mirrors ReaderCache.swift `bodyBridge`.
	function hoverLink(event: MouseEvent) {
		const link = event.type === "mouseover" && (event.target as Element | null)?.closest?.("a[href], area[href]");
		let url = link && !link.getAttribute("href")!.trim().startsWith("#") ? String((link as HTMLAnchorElement).href) : "";
		try {
			// A name before the @ can pose as the site.
			const parsed = new URL(url);
			if (/^https?:$/.test(parsed.protocol)) parsed.username = parsed.password = "";
			url = parsed.href;
		} catch {
			// Shown as written.
		}
		onhoverlink?.(url.slice(0, 500));
	}

	// Middle-click and ⌘-click, as in the browser (macOS: `opensBehind`).
	function opensBehind(event: MouseEvent) {
		return (event.button === 1 || event.metaKey || event.ctrlKey) && !event.shiftKey;
	}

	function decodeFragment(value: string) {
		try {
			return decodeURIComponent(value);
		} catch {
			return value;
		}
	}

	function handleLoad(frameId: number) {
		const height = updateFrameHeight(frameId);
		const doc = frameElements.get(frameId)?.contentDocument;
		const frame = frames.find((entry) => entry.id === frameId);
		if (!doc) {
			return;
		}

		if (frame && !loadReported.has(doc)) {
			loadReported.add(doc);
			recordPerformanceMetric(
				"email-frame-load",
				{
					loadMs: Math.round((performance.now() - frame.createdAt) * 10) / 10,
					srcdocBytes: frame.srcdoc.length,
					height: height ?? frame.height,
					domNodes: doc.getElementsByTagName("*").length,
					images: doc.images.length,
					mode,
					messageId,
					threadId,
				},
				accountId,
			);
		}

		// Fresh document per srcdoc load — old listeners die with the old doc.
		doc.addEventListener("keydown", forwardKeyEvent);
		doc.addEventListener("keyup", forwardKeyEvent);
		doc.addEventListener("click", handleLink);
		doc.addEventListener("auxclick", handleLink);
		if (onhoverlink) {
			doc.addEventListener("mouseover", hoverLink);
			doc.documentElement.addEventListener("mouseleave", hoverLink);
		}

		for (const image of Array.from(doc.images)) {
			image.addEventListener("load", () => updateFrameHeight(frameId), { once: true });
			image.addEventListener("error", () => updateFrameHeight(frameId), { once: true });
		}

		if (height !== null) {
			promotePendingFrame(frameId, height);
		}
		showPage(frameId);

		window.setTimeout(() => updateFrameHeight(frameId), 50);
		window.setTimeout(() => updateFrameHeight(frameId), 250);
		window.setTimeout(() => updateFrameHeight(frameId), 1000);
	}

	onMount(() => {
		const onResize = () => updateVisibleFrameHeight();
		window.addEventListener("resize", onResize);

		return () => {
			window.removeEventListener("resize", onResize);
		};
	});
</script>

<!-- Inset outside the iframe: an email's own body background would paint over in-document padding. -->
<div class="px-7 pb-5 pt-3">
	<div class="relative overflow-hidden bg-transparent" style={`height: ${iframeHeight}px;`}>
		{#each frames as frame (frame.id)}
			{#if frame.status === "pending"}
				<iframe
					{title}
					use:registerFrame={frame.id}
					aria-hidden="true"
					tabindex="-1"
					class="pointer-events-none absolute inset-0 block w-full border-0 bg-transparent opacity-0"
					sandbox="allow-downloads allow-popups allow-popups-to-escape-sandbox allow-same-origin"
					onload={() => handleLoad(frame.id)}
					style={`height: ${frame.height}px;`}
					srcdoc={frame.srcdoc}
				></iframe>
			{:else}
				<iframe
					{title}
					use:registerFrame={frame.id}
					data-email-body
					class="absolute inset-0 block w-full border-0 bg-transparent opacity-100"
					sandbox="allow-downloads allow-popups allow-popups-to-escape-sandbox allow-same-origin"
					onload={() => handleLoad(frame.id)}
					style={`height: ${frame.height}px;`}
					srcdoc={frame.srcdoc}
				></iframe>
			{/if}
		{/each}
	</div>
</div>
