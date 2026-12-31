<!-- The message body: rich text over the draft's HTML, with the core's suggestion as ghost text after the caret
     (macOS: RichTextEditor.swift). The HTML rules live in rich-text.ts. -->
<script lang="ts">
	import { tick, untrack } from "svelte";

	import { core, type CompletionRequest, type DraftAttachment } from "../core";
	import { toHtml } from "../workspace";
	import type { TextFormat } from "./FormatBar.svelte";
	import { resolveInlineImages } from "./inline-images";
	import { editorAttributes, elementRule, exportHtml, KEPT, keptAttributes, linkUrl, listMarker, pastedUrl, pasteHtml, plainText, typedUrl } from "./rich-text";

	interface Body {
		html: string;
		text: string;
	}

	interface Props extends Body {
		/** The draft's attachments, for the pictures the body shows. */
		attachments: DraftAttachment[];
		/** Who it's to and the thread it answers; the caret's text is added per request. */
		context: Omit<CompletionRequest, "text">;
		complete: boolean;
		inline: boolean;
		element?: HTMLDivElement | null;
		/** What the caret or selection is in, for the toolbar. */
		formats?: TextFormat[];
		onchange: (body: Body) => void;
		/** Hands over a way to add text at the caret, and null when the editor goes. */
		oninserter: (insert: ((text: string) => void) | null) => void;
		/** Files pasted into the message. */
		onfiles: (files: File[]) => void;
	}

	let { html, text, attachments, context, complete, inline, element = $bindable(null), formats = $bindable([]), onchange, oninserter, onfiles }: Props = $props();

	const mac = /mac/i.test(navigator.platform);
	const BLOCK = "address,article,blockquote,center,dd,div,dl,dt,h1,h2,h3,h4,h5,h6,li,ol,p,pre,section,td,th,ul";

	/** The HTML on screen, as last loaded or reported. */
	let shown: string | null = null;
	/** The body as it came in, reported as is while the editor still says the same. */
	let original: Body = { html: "", text: "" };
	let untouched = "";
	/** The style blocks that came with the mail, which would restyle the app if they were in the page. */
	let styles = "";
	let empty = $state(true);
	/** Whether a started list, which has its own marker, is all there is. */
	let listed = $state(false);

	const isEmpty = (el: HTMLElement) => !plainText(el).text && !el.querySelector("img,table,hr");

	/** Copies the mail's nodes into the page without anything that runs or loads. */
	function copyInto(parent: Node, from: Node) {
		for (const node of from.childNodes) {
			if (node.nodeType === Node.TEXT_NODE) {
				parent.appendChild(document.createTextNode(node.nodeValue ?? ""));
			} else if (node.nodeType === Node.ELEMENT_NODE) {
				const source = node as Element;
				const tag = source.localName;
				const rule = elementRule(tag);
				if (rule === "drop") continue;
				let into = parent;
				if (rule === "keep") {
					const copy = document.createElement(tag);
					for (const [name, value] of editorAttributes(tag, source.attributes)) copy.setAttribute(name, value);
					into = parent.appendChild(copy);
				}
				copyInto(into, source);
			}
		}
	}

	function load(el: HTMLDivElement, next: string) {
		// A parsed document is inert: its scripts don't run and its images don't load.
		const mail = new DOMParser().parseFromString(next, "text/html");
		styles = [...mail.querySelectorAll("style")].map((style) => style.outerHTML).join("");
		const content = document.createDocumentFragment();
		copyInto(content, mail.body);
		el.replaceChildren(content);
		// A line to type in, so the first one is a div like the rest.
		if (!el.firstChild) el.append(document.createElement("div"));
		if (isEmpty(el) && !el.querySelector("br")) el.firstElementChild?.append(document.createElement("br"));
		empty = isEmpty(el);
		listed = !!el.querySelector("li");
		original = { html, text };
		untouched = read(el);
		shown = next;
		caret = null;
		dismiss();
		link = null;

		const sources = attachments.flatMap((attachment) => attachment.source ?? []);
		for (const img of el.querySelectorAll<HTMLImageElement>(`img[${KEPT}]`)) {
			const src = keptAttributes(img).get("src");
			if (!src || !/^cid:/i.test(src)) continue;
			void resolveInlineImages(src, sources).then((url) => {
				if (url) img.src = url;
			});
		}
	}

	$effect(() => {
		const next = html || toHtml(text);
		if (element && next !== shown) untrack(() => load(element!, next));
	});

	/** What to keep of a style the browser wrote while joining or moving lines: only what makes a difference. */
	function addedStyle(node: unknown): string {
		const el = node as HTMLElement;
		if (!el.isConnected || !el.parentElement) return "";
		const own = getComputedStyle(el);
		const around = getComputedStyle(el.parentElement);
		return [...el.style]
			.map((name) => [name, el.style.getPropertyValue(name)])
			.filter(([name, value]) => value && !value.includes("var(") && own.getPropertyValue(name!) !== around.getPropertyValue(name!))
			.map(([name, value]) => `${name}: ${value}`)
			.join("; ");
	}

	const read = (el: HTMLElement) => (isEmpty(el) ? "" : styles + exportHtml(el, addedStyle));

	function oninput(event: Event) {
		if (!element) return;
		autoformatted = null;
		if (event instanceof InputEvent && event.inputType === "insertText" && event.data === " ") autoformat();
		empty = isEmpty(element);
		listed = !!element.querySelector("li");
		const now = read(element);
		const body = now === untouched ? original : { html: now, text: plainText(element).text };
		shown = body.html || toHtml(body.text);
		onchange(body);
		suggest();
	}

	// ---- suggestions ----

	let ghost = $state("");
	// The text before the caret that the ghost follows.
	let anchor = "";
	let ghostStyle = $state("");
	let ghostDir = $state<"ltr" | "rtl">("ltr");
	let request = 0;
	let timer: ReturnType<typeof setTimeout> | undefined;

	/** The selection, when it's in the message. */
	function selected(): Range | null {
		const selection = getSelection();
		if (!element || !selection?.rangeCount) return null;
		const range = selection.getRangeAt(0);
		return element.contains(range.commonAncestorContainer) ? range : null;
	}

	/** The text before the caret, when the caret ends its line. */
	function textBefore(): string | null {
		const range = selected();
		if (!element || !range?.collapsed) return null;
		const { before, after } = plainText(element, { bullets: false, caret: { node: range.startContainer, offset: range.startOffset } });
		return after.trim() ? null : before;
	}

	function dismiss() {
		ghost = "";
		request++;
		clearTimeout(timer);
	}

	function suggest() {
		clearTimeout(timer);
		const before = complete ? textBefore() : null;
		if (before === null) return dismiss();
		// Typing what the ghost shows keeps the rest in place instead of flickering.
		const typed = before.startsWith(anchor) ? before.slice(anchor.length) : null;
		if (typed !== null && ghost.startsWith(typed)) ghost = ghost.slice(typed.length);
		else ghost = "";
		anchor = before;
		placeGhost();
		const id = ++request;
		timer = setTimeout(() => {
			void core
				.complete({ ...context, text: before })
				.catch(() => undefined)
				.then((text) => {
					// No answer keeps what's left of the last suggestion, which still matches.
					if (id !== request || !text) return;
					ghost = text;
					placeGhost();
				});
		}, 40);
	}

	function caretRect(range: Range): DOMRect {
		const rects = range.getClientRects();
		if (rects.length) return rects[rects.length - 1]!;
		// An empty line has no text to measure.
		const { startContainer: node, startOffset } = range;
		const at = node.childNodes[startOffset] ?? node;
		return (at instanceof Element ? at : node instanceof Element ? node : node.parentElement!).getBoundingClientRect();
	}

	/** Lays the ghost over the caret's own line, indented to the caret, so it wraps like the text would. */
	function placeGhost() {
		const range = selected();
		if (!ghost || !element || !range) return;
		const node = range.startContainer;
		const parent = node instanceof Element ? node : node.parentElement!;
		const block = parent.closest<HTMLElement>(BLOCK) ?? element;
		const font = getComputedStyle(parent);
		const box = getComputedStyle(block);
		const caret = caretRect(range);
		const frame = element.parentElement!.getBoundingClientRect();
		const edges = block.getBoundingClientRect();
		const left = edges.left + parseFloat(box.paddingLeft) + parseFloat(box.borderLeftWidth);
		const right = edges.right - parseFloat(box.paddingRight) - parseFloat(box.borderRightWidth);
		const height = parseFloat(font.lineHeight) || caret.height;
		// The line's first letter with a direction sets it, as in the editor (unicode-bidi: plaintext).
		const letter = /\p{L}/u.exec(anchor.slice(anchor.lastIndexOf("\n") + 1) || ghost)?.[0] ?? "";
		ghostDir = /[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc]/.test(letter) ? "rtl" : "ltr";
		const indent = ghostDir === "rtl" ? right - caret.right : caret.left - left;
		ghostStyle = [
			`margin-top: ${caret.top + caret.height / 2 - height / 2 - frame.top}px`,
			`margin-left: ${left - frame.left}px`,
			`width: ${right - left}px`,
			`text-indent: ${Math.max(0, indent)}px`,
			`font: ${font.fontStyle} ${font.fontWeight} ${font.fontSize}/${height}px ${font.fontFamily}`,
		].join("; ");
	}

	/** Accepts the ghost, or its first word, through the browser so undo knows about it. */
	function accept(text: string) {
		document.execCommand("insertText", false, text);
	}

	// Drops the suggestion, pending ones too, which would land at the old caret; asks again at a line end.
	function moved() {
		const before = textBefore();
		if (before === anchor) return;
		dismiss();
		anchor = before ?? "";
		if (before !== null) suggest();
	}

	$effect(() => {
		if (!complete) dismiss();
	});

	// ---- keys ----

	const FORMATS: Record<string, TextFormat> = { b: "bold", i: "italic", u: "underline", k: "link" };
	const SHIFT_FORMATS: Record<string, TextFormat> = { x: "strike", "7": "numbered", "8": "bulleted" };
	const COMMANDS = {
		bold: "bold",
		italic: "italic",
		underline: "underline",
		strike: "strikeThrough",
		bulleted: "insertUnorderedList",
		numbered: "insertOrderedList",
	} as const;
	let plainPaste = false;

	/** Runs a toolbar button or shortcut on the selection. */
	export function format(format: TextFormat) {
		takeCaret();
		if (format === "link") void openLink();
		else if (format === "clearformat") {
			document.execCommand("removeFormat");
			document.execCommand("unlink");
		} else document.execCommand(COMMANDS[format]);
		readFormats();
	}

	function readFormats() {
		const range = selected();
		if (!range) {
			if (formats.length) formats = [];
			return;
		}
		const next = (Object.keys(COMMANDS) as (keyof typeof COMMANDS)[]).filter((format) => document.queryCommandState(COMMANDS[format]));
		const link = around(range, "a[href]");
		// A link's own underline isn't the underline button's.
		const now: TextFormat[] = link ? [...next.filter((format) => format !== "underline"), "link"] : next;
		if (now.join() !== formats.join()) formats = now;
	}

	/** The closest element of the message around where `range` starts that matches. */
	function around(range: Range, selector: string): HTMLElement | null {
		const node = range.startContainer;
		const found = (node instanceof Element ? node : node.parentElement)?.closest<HTMLElement>(selector);
		return found && found !== element && element?.contains(found) ? found : null;
	}

	/** What's between the start of `block` and the caret. */
	function upTo(range: Range, block: Element): Range {
		const before = document.createRange();
		before.setStart(block, 0);
		before.setEnd(range.startContainer, range.startOffset);
		return before;
	}

	/** The text that started a list in the last edit, which Backspace and undo bring back. */
	let autoformatted: string | null = null;

	/** After a space: "- " or "1. " at the start of a line starts a list, and an address becomes a link. */
	function autoformat() {
		const range = selected();
		if (!range?.collapsed || range.startContainer.nodeType !== Node.TEXT_NODE || around(range, "a, pre")) return;
		const block = around(range, BLOCK);
		if (block && !around(range, "li")) {
			const before = upTo(range, block);
			const command = before.cloneContents().querySelector("br, img") ? null : listMarker(before.toString());
			if (command) {
				const typed = before.toString();
				select(before);
				document.execCommand("delete");
				document.execCommand(COMMANDS[command]);
				autoformatted = typed;
				return;
			}
		}
		linkTyped(range);
	}

	/** Links the address the caret follows, and leaves the caret after it. */
	function linkTyped(range: Range) {
		const node = range.startContainer;
		if (node.nodeType !== Node.TEXT_NODE || around(range, "a, pre")) return;
		const found = typedUrl(node.nodeValue!.slice(0, range.startOffset));
		if (!found) return;
		const address = document.createRange();
		address.setStart(node, found.start);
		address.setEnd(node, found.end);
		const past = range.startOffset - found.end;
		select(address);
		document.execCommand("createLink", false, found.url);
		const link = selected() && around(selected()!, "a");
		const rest = link?.nextSibling;
		if (rest?.nodeType === Node.TEXT_NODE && past) getSelection()?.collapse(rest, past);
		else if (link) getSelection()?.collapse(link.parentNode, [...link.parentNode!.childNodes].indexOf(link) + 1);
	}

	/** Backspace at the start of an item and Tab anywhere in one; false when the key isn't about a list. */
	function listKey(event: KeyboardEvent): boolean {
		const range = selected();
		const item = range && around(range, "li");
		if (!range || !item) return false;
		if (event.key === "Tab") {
			// The first item has none to go under.
			if (event.shiftKey) document.execCommand("outdent");
			else if (item.previousElementSibling) document.execCommand("indent");
			return true;
		}
		if (event.key !== "Backspace" || !range.collapsed) return false;
		const before = upTo(range, item);
		if (before.toString() || before.cloneContents().querySelector("br, img, li")) return false;
		document.execCommand("outdent");
		return true;
	}

	function onkeydown(event: KeyboardEvent) {
		plainPaste = false;
		if (event.isComposing) return;
		const undoing = autoformatted !== null && !event.altKey && !event.shiftKey &&
			(event.key === "Backspace" ? !event.metaKey && !event.ctrlKey : event.key.toLowerCase() === "z" && (mac ? event.metaKey : event.ctrlKey));
		if (undoing) {
			event.preventDefault();
			event.stopPropagation();
			const typed = autoformatted!;
			// Only the list: the browser would undo the marker going together with the typing before it.
			document.execCommand("undo");
			document.execCommand("insertText", false, typed);
			return;
		}
		if (ghost && !event.metaKey && !event.ctrlKey && !event.shiftKey) {
			if (textBefore() !== anchor) {
				dismiss();
			} else if ((event.key === "Tab" || event.key === "ArrowRight") && !event.altKey) {
				event.preventDefault();
				accept(ghost);
				return;
			} else if (event.key === "ArrowRight") {
				event.preventDefault();
				accept(ghost.match(/^\s*\S+/)?.[0] ?? ghost);
				return;
			} else if (event.key === "Escape" && !event.altKey) {
				// Marks it handled so the composer stays open (shortcuts.ts).
				event.preventDefault();
				dismiss();
				return;
			}
		}

		if (!event.metaKey && !event.ctrlKey && !event.altKey) {
			if (listKey(event)) event.preventDefault();
			else if (event.key === "Enter" && selected()?.collapsed) linkTyped(selected()!);
		}

		// Ctrl on a Mac is for the system's own text keys (Ctrl+K deletes to the end of the line).
		if (event.altKey || (mac ? !event.metaKey || event.ctrlKey : !event.ctrlKey || event.metaKey)) return;
		// Digits by position, since Shift changes them; letters too on layouts without Latin ones.
		const key = /^[a-z]$/i.test(event.key) ? event.key.toLowerCase() : event.code.replace(/^(Key|Digit)/, "").toLowerCase();
		plainPaste = event.shiftKey && key === "v";
		const command = (event.shiftKey ? SHIFT_FORMATS : FORMATS)[key];
		if (!command) return;
		event.preventDefault();
		event.stopPropagation();
		format(command);
	}

	function onfocus() {
		// Tags rather than styles, and a div per line: what the mail is made of.
		document.execCommand("styleWithCSS", false, "false");
		document.execCommand("defaultParagraphSeparator", false, "div");
		suggest();
	}

	// ---- links ----

	let link = $state<{ url: string; editing: boolean; invalid: boolean; top: number; left: number } | null>(null);
	let linkInput = $state<HTMLInputElement | null>(null);
	let linkRange: Range | null = null;

	async function openLink() {
		const range = selected();
		if (!range || !element) return;
		const current = around(range, "a");
		linkRange = range.cloneRange();
		// With the caret in a link, the whole link changes.
		if (current && range.collapsed) linkRange.selectNodeContents(current);
		const at = caretRect(range);
		const frame = element.parentElement!.parentElement!.getBoundingClientRect();
		dismiss();
		link = {
			url: current?.getAttribute("href") ?? "",
			editing: !!current,
			invalid: false,
			top: at.bottom - frame.top + 6,
			left: Math.max(0, Math.min(at.left - frame.left, frame.width - 300)),
		};
		await tick();
		linkInput?.focus();
		linkInput?.select();
	}

	function closeLink() {
		link = null;
		element?.focus({ preventScroll: true });
		if (linkRange) select(linkRange);
	}

	function applyLink() {
		if (!link) return;
		const typed = link.url.trim();
		const url = linkUrl(typed);
		if (typed && !url) {
			link.invalid = true;
			return;
		}
		closeLink();
		if (!url) document.execCommand("unlink");
		else if (linkRange?.collapsed) insertHtml(pasteLink(url));
		else document.execCommand("createLink", false, url);
		getSelection()?.collapseToEnd();
	}

	function pasteLink(url: string) {
		const a = document.createElement("a");
		a.href = url;
		a.textContent = url.replace(/^mailto:/i, "");
		return a.outerHTML;
	}

	function linkKeydown(event: KeyboardEvent) {
		if (event.isComposing) return;
		if (event.key === "Enter" && !event.metaKey && !event.ctrlKey) {
			event.preventDefault();
			event.stopPropagation();
			applyLink();
		} else if (event.key === "Escape") {
			// Closes the link box, not the composer.
			event.preventDefault();
			event.stopPropagation();
			closeLink();
		}
	}

	function onclick(event: MouseEvent) {
		moved();
		const target = event.target instanceof Element ? event.target.closest("a") : null;
		if (!target?.href) return;
		event.preventDefault();
		if (mac ? event.metaKey : event.ctrlKey) window.open(target.href, "_blank", "noopener");
	}

	// ---- paste and drop ----

	let dragging = false;

	function select(range: Range) {
		const selection = getSelection();
		selection?.removeAllRanges();
		selection?.addRange(range);
	}

	const insertHtml = (value: string) => document.execCommand("insertHTML", false, value);

	/** Where the caret was when the editor lost the keyboard; the top until then, above a signature or quote. */
	let caret: Range | null = null;

	/** Gives the editor the keyboard, at the caret it last had. */
	function takeCaret() {
		if (!element) return;
		if (!selected()) {
			const range = caret ?? document.createRange();
			if (!caret) {
				const first = element.firstElementChild ?? element;
				// Text already there keeps its own line.
				if (first.textContent?.trim()) {
					const line = document.createElement("div");
					line.append(document.createElement("br"));
					element.prepend(line);
					range.setStart(line, 0);
				} else range.setStart(first, 0);
			}
			element.focus({ preventScroll: true });
			select(range);
		}
	}

	function insertAtCaret(value: string) {
		takeCaret();
		if (value.includes("\n")) insertHtml(toHtml(value));
		else document.execCommand("insertText", false, value);
	}

	$effect(() => {
		untrack(() => oninserter(insertAtCaret));
		return () => oninserter(null);
	});

	function insert(data: DataTransfer, plain: boolean) {
		const files = [...data.files];
		const plainValue = data.getData("text/plain").replace(/\r\n?/g, "\n");
		const markup = plain ? "" : data.getData("text/html");
		const rich = markup ? pasteHtml(new DOMParser().parseFromString(markup, "text/html").body) : "";
		const url = pastedUrl(plainValue);
		// A copied file brings its name as text; Office brings a picture of the text it copied.
		if (files.length && !rich) onfiles(files);
		else if (url && !plain && !selected()?.collapsed) document.execCommand("createLink", false, url);
		else if (rich) insertHtml(rich);
		else if (plainValue.includes("\n")) insertHtml(toHtml(plainValue.replace(/\t/g, "    ")));
		else if (plainValue) document.execCommand("insertText", false, plainValue);
	}

	function onpaste(event: ClipboardEvent) {
		if (!event.clipboardData) return;
		event.preventDefault();
		insert(event.clipboardData, plainPaste);
		plainPaste = false;
	}

	function ondrop(event: DragEvent) {
		// Moving the message's own content is the browser's job, and the card attaches files.
		if (dragging || !event.dataTransfer || event.dataTransfer.files.length) return;
		event.preventDefault();
		const range = document.caretRangeFromPoint(event.clientX, event.clientY);
		element?.focus({ preventScroll: true });
		if (range && element?.contains(range.startContainer)) select(range);
		insert(event.dataTransfer, false);
	}
</script>

<svelte:document onselectionchange={readFormats} />

<div class={["relative mt-3 grid", !inline && "min-h-0 grid-rows-[minmax(0,1fr)]"]}>
	<div class={["grid", !inline && "min-h-0 grid-rows-[minmax(0,1fr)] overflow-hidden"]}>
		<div
			bind:this={element}
			contenteditable="true"
			role="textbox"
			tabindex="0"
			aria-multiline="true"
			aria-label="Message"
			aria-placeholder="Write your message…"
			spellcheck="true"
			{oninput}
			{onfocus}
			onblur={() => {
				caret = selected()?.cloneRange() ?? caret;
				dismiss();
			}}
			{onkeydown}
			onkeyup={moved}
			{onclick}
			onmouseover={(event) => {
				// The browser doesn't name links in text being edited (macOS: NSTextView's own link tooltips).
				event.currentTarget.title = (event.target as Element).closest<HTMLAnchorElement>("a[href]")?.href ?? "";
			}}
			{onpaste}
			{ondrop}
			ondragstart={() => (dragging = true)}
			ondragend={() => (dragging = false)}
			onscroll={placeGhost}
			class={[
				"rich-body min-w-0 font-sans text-[16px] leading-[1.6] outline-none [grid-area:1/1]",
				// Grows with the text, like Superhuman; the page's card stops at the window and scrolls inside.
				inline ? "min-h-[120px] overflow-x-auto overflow-y-hidden" : "max-h-full min-h-[220px] overflow-auto",
			]}
		></div>
		{#if ghost}
			<div
				aria-hidden="true"
				dir={ghostDir}
				style={ghostStyle}
				class="pointer-events-none self-start whitespace-pre-wrap break-words text-ink-4 [grid-area:1/1]"
			>{ghost}</div>
		{:else if empty && !listed}
			<div aria-hidden="true" class="pointer-events-none self-start text-[16px] leading-[1.6] text-ink-4 [grid-area:1/1]">Write your message…</div>
		{/if}
	</div>
	{#if link}
		<form
			onsubmit={(event) => {
				event.preventDefault();
				applyLink();
			}}
			onfocusout={(event) => {
				if (!event.currentTarget.contains(event.relatedTarget as Node | null)) link = null;
			}}
			style="top: {link.top}px; left: {link.left}px; box-shadow: 0 16px 40px oklch(0.2 0.01 60 / 0.16);"
			class="absolute z-50 flex w-[300px] items-center gap-1 rounded-[10px] border border-line-2 bg-bg-2 p-1.5"
		>
			<input
				bind:this={linkInput}
				bind:value={link.url}
				oninput={() => link && (link.invalid = false)}
				onkeydown={linkKeydown}
				aria-label="Link address"
				aria-invalid={link.invalid}
				placeholder="Paste or type a link"
				autocomplete="off"
				spellcheck="false"
				class={["h-8 min-w-0 flex-1 border-none bg-transparent px-2 text-[13px] outline-none placeholder:text-ink-4", link.invalid ? "text-warn" : "text-ink"]}
			/>
			<button type="submit" class="h-8 rounded-[7px] px-2.5 text-[13px] font-medium text-ink-2 hover:bg-bg-3 hover:text-ink">
				{link.editing && !link.url.trim() ? "Remove" : "Link"}
			</button>
		</form>
	{/if}
</div>

<style>
	/* Reads like the sent mail above it (`.plain-body` in email_render.rs). Mail keeps its own look, which the
	   app's reset would flatten, and can't draw outside the editor. */
	.rich-body {
		color: var(--mail-ink);
		contain: paint;
		overflow-wrap: anywhere;
		tab-size: 4;
	}
	.rich-body :global(:where(div, p, li, h1, h2, h3, h4, h5, h6, blockquote, td, th):not([dir])) {
		unicode-bidi: plaintext;
	}
	.rich-body :global(:where(p, blockquote, h1, h2, h3, h4, h5, h6, ul, ol, dl, dd, pre, figure, hr)) {
		margin: revert;
	}
	.rich-body :global(:where(h1, h2, h3, h4, h5, h6)) {
		font-size: revert;
		font-weight: revert;
	}
	.rich-body :global(:where(ul, ol)) {
		margin: 0 0 14px;
		padding-inline-start: 22px;
	}
	.rich-body :global(:where(ul, ol) :where(ul, ol)) {
		margin-bottom: 0;
	}
	.rich-body :global(:where(li)) {
		margin: 4px 0;
	}
	.rich-body :global(:where(ul)) {
		list-style: disc;
	}
	.rich-body :global(:where(ul, ol) :where(ul)) {
		list-style: circle;
	}
	.rich-body :global(:where(ul, ol) :where(ul, ol) :where(ul)) {
		list-style: square;
	}
	.rich-body :global(:where(ol)) {
		list-style: decimal;
	}
	.rich-body :global(:where(a)) {
		color: var(--mail-link);
		text-decoration: underline;
		text-underline-offset: 2px;
		cursor: text;
	}
	.rich-body :global(:where(img)) {
		display: inline;
		max-width: 100%;
	}
	.rich-body :global(:where(table[border]:not([border="0"]) :is(td, th))) {
		border: 1px solid var(--line);
	}
	/* Colours picked for a white page are unreadable on a dark one; they still go out with the mail. */
	:global(.dark) .rich-body :global(:is([style], [color], [bgcolor]):not(a)) {
		color: inherit !important;
		background-color: transparent !important;
	}
</style>
