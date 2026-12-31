<!-- Minimal thread reading surface — message as a page, following the v5 mockup. -->
<script lang="ts">

	import { untrack } from "svelte";
	import { SvelteMap, SvelteSet } from "svelte/reactivity";

	import { startReaderScrollTracking } from "../performance";
	import {
		closeComposer,
		closePrimaryDetail,
		composeMailto,
		downloadAttachment,
		fileExtension,
		formatAttachmentSize,
		formatFullDateTime,
		formatMessageTime,
		formatViews,
		getWorkspaceContext,
		hasTextSelection,
		isSending,
		MessageFolds,
		ThreadFind,
	} from "../workspace";
	import type { Command } from "../core";
	import type { IconName } from "../icons";
	import { tooltip } from "../tooltip.svelte";
	import AttachmentPreview from "./AttachmentPreview.svelte";
	import ComposerCard from "./ComposerCard.svelte";
	import EmailBodyFrame from "./email-body-frame.svelte";
	import FindBar from "./FindBar.svelte";
	import Icon from "./Icon.svelte";
	import KeyCap from "./KeyCap.svelte";
	import PageBackButton from "./PageBackButton.svelte";
	import PageTitle from "./PageTitle.svelte";

	interface Props {
		onback?: () => void;
		/** Runs a shared command on the open thread. */
		onaction?: (command: Command) => void;
	}

	let { onback, onaction }: Props = $props();

	const HINTS: [string[], string][] = [
		[["r"], "reply"],
		[["e"], "archive"],
		[["#"], "trash"],
		[["h"], "snooze"],
		[["j", "k"], "next / prev"],
		[["esc"], "back"],
	];

	type ToolbarAction = { command: Command; icon: IconName; label: string; key: string };
	// Grouped like the keyboard: done · triage · destroy.
	const toolbar: ToolbarAction[][] = [
		[{ command: "Archive", icon: "archive", label: "Archive", key: "E" }],
		[
			{ command: "MarkUnread", icon: "mailunread", label: "Mark unread", key: "U" },
			{ command: "Star", icon: "star", label: "Star", key: "S" },
			{ command: "Snooze", icon: "alarm", label: "Snooze", key: "H" },
		],
		[{ command: "Trash", icon: "trash", label: "Trash", key: "#" }],
	];

	const ws = getWorkspaceContext();
	const detail = $derived(ws.threadDetail);
	const thread = $derived(detail?.thread ?? null);
	const messages = $derived(detail?.messages ?? []);
	const threadKey = $derived(thread ? `${thread.account_id}:${thread.id}` : "");
	const trashed = $derived(new Set(detail?.trashed_message_ids ?? []));
	const reading = new MessageFolds(() => detail);
	const openIds = $derived(reading.openIds);
	const folds = $derived(reading.folds);
	const newestId = $derived(reading.newestId);

	const find = new ThreadFind(ws, () => detail, reading);
	$effect(() => {
		void threadKey;
		return () => (ws.findOpen = false);
	});

	// The card takes the email's page colour, so the header never sits on a different shade.
	const canvases = new SvelteMap<string, "light" | "dark">();

	const trackers = new SvelteMap<string, string[]>();
	// An older extension doesn't send `views`.
	const views = $derived(new Map((detail?.views ?? []).map((view) => [view.message_id, view])));

	// Messages showing From/To/Cc/Date in full.
	const headersShown = new SvelteSet<string>();

	function toggleHeader(id: string) {
		if (headersShown.has(id)) headersShown.delete(id);
		else headersShown.add(id);
	}

	let scrollElement = $state<HTMLElement | null>(null);
	let mainElement = $state<HTMLElement | null>(null);
	let subjectElement = $state<HTMLElement | null>(null);
	let scrolled = $state(false);

	// A thread opens on its newest message.
	$effect(() => {
		void threadKey;
		if (!scrollElement || !mainElement) return;
		// The scroller is reused across threads, so a new one never opens at the last one's offset.
		scrollElement.scrollTop = 0;
		if (untrack(() => messages.length) < 2) return;
		return holdNewest(scrollElement, mainElement);
	});

	// A reply takes its composer's place as it's sent.
	const sendingId = $derived(messages.filter(isSending).at(-1)?.id);
	$effect(() => {
		if (sendingId && scrollElement && mainElement) return holdNewest(scrollElement, mainElement);
	});

	/** Keeps the newest message in view while bodies size. */
	function holdNewest(scroller: HTMLElement, main: HTMLElement) {
		return hold(scroller, main, () => {
			const newest = main.querySelector<HTMLElement>("[data-newest]");
			if (!newest) return;
			const gap = parseFloat(getComputedStyle(subjectElement ?? main).marginBottom) || 0;
			scroller.scrollTop +=
				newest.getBoundingClientRect().top - scroller.getBoundingClientRect().top - (subjectElement?.offsetHeight ?? 0) - gap;
		});
	}

	// The current match, in the middle of the page unless it already shows.
	const match = $derived(find.current && `${find.current.id} ${find.current.index} ${find.query}`);
	$effect(() => {
		if (!match || !scrollElement || !mainElement) return;
		const scroller = scrollElement;
		const { id, index } = untrack(() => find.current!);
		return hold(scroller, mainElement, () => {
			const rect = find.results.get(id)?.rect(index);
			if (!rect) return;
			const page = scroller.getBoundingClientRect();
			const top = page.top + (subjectElement?.offsetHeight ?? 0) + 48;
			const bottom = page.bottom - 72;
			if (rect.top < top || rect.bottom > bottom) scroller.scrollTop += (rect.top + rect.bottom - top - bottom) / 2;
		});
	});

	/** Runs `pin` as the page changes size, until the reader scrolls or types. */
	function hold(scroller: HTMLElement, main: HTMLElement, pin: () => void) {
		const observer = new ResizeObserver(pin);
		observer.observe(main);
		const timer = setTimeout(release, 2000);
		const inputs = ["wheel", "touchmove", "pointerdown"] as const;
		for (const type of inputs) scroller.addEventListener(type, release, { passive: true });
		window.addEventListener("keydown", release);
		function release() {
			observer.disconnect();
			clearTimeout(timer);
			for (const type of inputs) scroller.removeEventListener(type, release);
			window.removeEventListener("keydown", release);
		}
		return release;
	}

	$effect(() => {
		if (!scrollElement) return;
		return startReaderScrollTracking({
			element: scrollElement,
			accountId: () => ws.activeAccountId,
			context: () => ({
				threadId: thread?.id ?? null,
				messageCount: messages.length,
			}),
		});
	});

	async function goBack() {
		// Keeps the draft's unsaved edits.
		if (ws.composer) await closeComposer(ws);
		if (onback) {
			onback();
			return;
		}
		void closePrimaryDetail(ws);
	}
</script>

{#if detail && thread}
	<div class="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-bg">
		<PageBackButton onclick={() => void goBack()} label="Back to list" hint="Back to list  Esc" />

		<div class="absolute right-10 top-[10px] z-10 flex items-center gap-1">
			{#each toolbar as group, i (i)}
				{#if i > 0}<span class="mx-1.5 h-4 w-px bg-line-2" aria-hidden="true"></span>{/if}
				{#each group as action (action.command)}
					<button
						type="button"
						onclick={() => onaction?.(action.command)}
						use:tooltip={`${action.label}  ${action.key}`}
						aria-label={action.label}
						class={[
							"grid size-8 place-items-center rounded-[8px] hover:bg-bg-3 active:scale-[0.97]",
							action.command === "Star" && thread.starred ? "text-star" : "text-ink-3 hover:text-ink",
						]}
					>
						<Icon name={action.command === "Star" && thread.starred ? "starfilled" : action.icon} size={17} />
					</button>
				{/each}
			{/each}
		</div>

		{#if ws.findOpen}<FindBar {find} />{/if}

		<div
			bind:this={scrollElement}
			onscroll={() => (scrolled = (scrollElement?.scrollTop ?? 0) > 0)}
			class="min-h-0 flex-1 overflow-y-auto px-8 pb-24"
		>
			<PageTitle bind:element={subjectElement} title={thread.subject || "(no subject)"} {scrolled} />
			<main bind:this={mainElement} class="mx-auto flex w-full max-w-[680px] flex-col gap-0.5">
				{#each messages as message, index (reading.keyOf(message.id))}
					{@const open = openIds.has(message.id)}
					{@const prevOpen = index > 0 && openIds.has(messages[index - 1].id)}
					{@const gap = index === 0 ? "" : open || prevOpen ? "mt-3" : ""}
					{#if folds.hidden.has(index)}
						{#if folds.starts.has(index)}
							{@const count = folds.starts.get(index) ?? 0}
							<button
								type="button"
								onclick={() => reading.showAll()}
								class="group flex w-full items-center gap-4 px-7 py-2.5 text-[13px] font-medium text-ink-4 transition-colors duration-100 hover:text-ink-2 active:text-ink motion-reduce:transition-none"
							>
								<span class="h-px flex-1 bg-line transition-colors duration-100 group-hover:bg-line-2"></span>
								Show {count} more messages
								<span class="h-px flex-1 bg-line transition-colors duration-100 group-hover:bg-line-2"></span>
							</button>
						{/if}
					{:else if !open && trashed.has(message.id)}
						<button
							type="button"
							onclick={() => reading.toggle(message.id)}
							class={["block w-full px-7 py-2.5 text-left text-[15px] text-ink-4", gap]}
						>
							This message was moved to Trash. <span class="text-accent hover:underline">Show message.</span>
						</button>
					{:else if !open}
						<button
							type="button"
							onclick={() => reading.toggle(message.id)}
							use:tooltip={"Show message"}
							class={["flex w-full min-w-0 items-baseline gap-4 rounded-lg px-7 py-2.5 text-left hover:bg-bg-2", gap]}
						>
							<span class="w-32 shrink-0 truncate text-[15px] font-semibold text-ink-2">
								{message.from_parts.full_name || message.from_parts.email}
							</span>
							<span class="min-w-0 flex-1 truncate text-[15px] text-ink-3">{message.snippet}</span>
							<time
								datetime={new Date(message.received_at).toISOString()}
								class="shrink-0 text-[12px] font-medium uppercase tracking-[0.6px] text-ink-4"
							>
								{formatMessageTime(message)}
							</time>
						</button>
					{:else}
						{@const view = views.get(message.id)}
						{@const blocked = trackers.get(message.id) ?? []}
						{@const files = message.attachments.filter((attachment) => !attachment.inline)}
						<article
							data-newest={message.id === newestId || undefined}
							class={[
								"overflow-hidden rounded-xl",
								canvases.get(message.id) === "light" ? "email-canvas-light bg-white" : "bg-bg-2",
								gap,
							]}
						>
							<!-- The whole header row collapses the message; the chevron only shows its details. -->
							<div
								role="button"
								tabindex={message.id !== newestId ? 0 : -1}
								aria-disabled={message.id === newestId}
								onclick={() => message.id !== newestId && !hasTextSelection() && reading.toggle(message.id)}
								onkeydown={(event) => {
									if (message.id !== newestId && (event.key === "Enter" || event.key === " ")) {
										event.preventDefault();
										reading.toggle(message.id);
									}
								}}
								class="flex min-w-0 items-center gap-2 px-7 pt-3.5 aria-disabled:cursor-default"
							>
								<span class="min-w-0 truncate text-[15px] font-semibold text-ink">
									{detail.header_lines[index] ?? (message.from_parts.full_name || message.from_parts.email)}
								</span>
								<button
									type="button"
									onclick={(event) => {
										event.stopPropagation();
										toggleHeader(message.id);
									}}
									onkeydown={(event) => {
										// Its own Enter/Space shouldn't also collapse the row; Esc and shortcuts still reach the app.
										if (event.key === "Enter" || event.key === " ") event.stopPropagation();
									}}
									use:tooltip={headersShown.has(message.id) ? "Hide details" : "Show details"}
									aria-label={headersShown.has(message.id) ? "Hide details" : "Show details"}
									aria-expanded={headersShown.has(message.id)}
									class="grid size-6 shrink-0 place-items-center rounded text-ink-4 hover:bg-bg-3 hover:text-ink"
								>
									<Icon name="chevron" size={13} class={headersShown.has(message.id) ? "-rotate-90" : "rotate-90"} />
								</button>
								<span class="ml-auto flex shrink-0 items-center gap-2 text-ink-4">
									{#if view}
										<span
											use:tooltip={formatViews(view, 20)}
											class={["flex items-center gap-1.5 text-[12px] font-medium", view.count > 0 && "text-ink-2"]}
										>
											<Icon name="view" size={14} />{view.count > 0 ? "Viewed" : "Not viewed"}
										</span>
									{/if}
									{#if blocked.length}
										<span use:tooltip={`Blocked tracking by ${blocked.join(", ")}`} role="img" aria-label={`Blocked tracking by ${blocked.join(", ")}`}>
											<Icon name="shield" size={14} />
										</span>
									{/if}
								</span>
								<time
									datetime={new Date(message.received_at).toISOString()}
									class="shrink-0 text-[12px] font-medium uppercase tracking-[0.6px] text-ink-4"
								>
									{formatMessageTime(message)}
								</time>
								<!-- Replies answer the thread's newest message, so only it gets the arrows. -->
								{#if message.id === newestId}
									<span class="-mr-1.5 flex shrink-0 items-center">
										{#each [{ command: "Reply", icon: "reply", label: "Reply  R" }, { command: "Forward", icon: "forward", label: "Forward  F" }] as const as action (action.command)}
											<button
												type="button"
												onclick={(event) => {
													event.stopPropagation();
													onaction?.(action.command);
												}}
												use:tooltip={action.label}
												aria-label={action.label.split("  ")[0]}
												class="grid size-7 place-items-center rounded-[7px] text-ink-4 hover:bg-bg-3 hover:text-ink"
											>
												<Icon name={action.icon} size={15} />
											</button>
										{/each}
									</span>
								{/if}
							</div>
							{#if headersShown.has(message.id)}
								<dl class="m-0 grid grid-cols-[56px_1fr] gap-x-3 gap-y-1 px-7 pb-1 pt-2 text-[14px]">
									<dt class="text-ink-4">From</dt>
									<dd class="m-0 min-w-0 break-words text-ink-2">{message.from}</dd>
									{#if message.to.length}
										<dt class="text-ink-4">To</dt>
										<dd class="m-0 min-w-0 break-words text-ink-2">{message.to.join(", ")}</dd>
									{/if}
									{#if message.cc.length}
										<dt class="text-ink-4">Cc</dt>
										<dd class="m-0 min-w-0 break-words text-ink-2">{message.cc.join(", ")}</dd>
									{/if}
									{#if message.bcc.length}
										<dt class="text-ink-4">Bcc</dt>
										<dd class="m-0 min-w-0 break-words text-ink-2">{message.bcc.join(", ")}</dd>
									{/if}
									{#if message.reply_to.length && message.reply_to.join() !== message.from}
										<dt class="text-ink-4">Reply to</dt>
										<dd class="m-0 min-w-0 break-words text-ink-2">{message.reply_to.join(", ")}</dd>
									{/if}
									<dt class="text-ink-4">Date</dt>
									<dd class="m-0 text-ink-2">{formatFullDateTime(message.received_at)}</dd>
									{#if view}
										<dt class="text-ink-4">Views</dt>
										<dd class="m-0 whitespace-pre-line text-ink-2">{formatViews(view)}</dd>
									{/if}
									{#if blocked.length}
										<dt class="text-ink-4">Blocked</dt>
										<dd class="m-0 min-w-0 break-words text-ink-2">{blocked.join(", ")}</dd>
									{/if}
								</dl>
							{/if}

							<EmailBodyFrame
								title={`Message from ${message.from_parts.full_name || message.from_parts.email}`}
								html={message.body_html}
								text={message.body_text}
								mode={message.has_html ? "html" : "plain"}
								appearance={ws.isDarkTheme ? "dark" : "light"}
								accountId={message.account_id}
								messageId={message.id}
								threadId={message.thread_id}
								attachments={message.attachments}
								oncanvas={(canvas) => canvases.set(message.id, canvas)}
								blockTrackers={ws.settings.block_trackers}
								ontrackers={(names) => trackers.set(message.id, names)}
								onmailto={(url) => void composeMailto(ws, url)}
								find={find.request(message.id)}
								onfind={(matches) => (matches ? find.results.set(message.id, matches) : find.results.delete(message.id))}
							/>

							{#if files.length > 0}
								<div class="flex flex-wrap gap-2.5 px-7 pb-5 pt-1">
									{#each files as attachment, index (attachment.id)}
										<div class="inline-flex max-w-full overflow-hidden rounded-lg border border-line bg-bg-2 text-ink-2 has-disabled:opacity-60">
											<button
												type="button"
												disabled={!attachment.attachment_id}
												onclick={() => (ws.attachmentPreview = { files, index })}
												class="inline-flex min-w-0 items-baseline gap-2 py-2 pl-3.5 pr-2.5 text-[13px] enabled:hover:bg-bg-3"
											>
												<span class="truncate">{attachment.filename}</span>
												<span class="shrink-0 text-[11.5px] text-ink-4">
													{formatAttachmentSize(attachment.size)} · {fileExtension(attachment.filename).toUpperCase() || "FILE"}
												</span>
											</button>
											<button
												type="button"
												disabled={!attachment.attachment_id}
												onclick={() => void downloadAttachment(ws, attachment)}
												class="grid w-9 shrink-0 place-items-center border-l border-line text-ink-4 enabled:hover:bg-bg-3 enabled:hover:text-ink"
												aria-label={`Download ${attachment.filename}`}
												use:tooltip={"Download"}
											>
												<Icon name="download" size={14} />
											</button>
										</div>
									{/each}
								</div>
							{/if}
						</article>
					{/if}
				{/each}
				{#if ws.composer?.draft.thread_id === thread.id}
					<div class="mt-3"><ComposerCard inline /></div>
				{/if}
			</main>
		</div>

		{#if !ws.composer}
			<div
				class="hint-bar pointer-events-none absolute inset-x-0 bottom-0 flex h-[52px] items-end justify-center px-5 pb-2.5 text-[12.5px] text-ink-4"
				aria-label="Reader keyboard shortcuts"
			>
				<div class="hint-blur absolute inset-0" aria-hidden="true"></div>
				<div class="relative flex flex-wrap items-center justify-center gap-x-6 gap-y-1">
					{#each HINTS as [keys, label] (label)}
						<span class="flex items-center gap-2">
							<span class="flex gap-[3px]">
								{#each keys as key (key)}<KeyCap char={key} />{/each}
							</span>
							{label}
						</span>
					{/each}
				</div>
			</div>
		{/if}
	</div>
{/if}

{#if ws.attachmentPreview}
	<AttachmentPreview {...ws.attachmentPreview} />
{/if}

<style>
	/* Eased fade and a blur that ramps in with it, so text doesn't band behind the hints. */
	.hint-bar {
		background: linear-gradient(
			to bottom,
			color-mix(in srgb, var(--bg) 0%, transparent) 0.0%,
			color-mix(in srgb, var(--bg) 1.3%, transparent) 3.0%,
			color-mix(in srgb, var(--bg) 4.9%, transparent) 6.2%,
			color-mix(in srgb, var(--bg) 10.4%, transparent) 9.2%,
			color-mix(in srgb, var(--bg) 17.5%, transparent) 12.2%,
			color-mix(in srgb, var(--bg) 25.9%, transparent) 15.4%,
			color-mix(in srgb, var(--bg) 35.2%, transparent) 18.4%,
			color-mix(in srgb, var(--bg) 45.0%, transparent) 21.4%,
			color-mix(in srgb, var(--bg) 55.0%, transparent) 24.6%,
			color-mix(in srgb, var(--bg) 64.8%, transparent) 27.6%,
			color-mix(in srgb, var(--bg) 74.1%, transparent) 30.6%,
			color-mix(in srgb, var(--bg) 82.5%, transparent) 33.8%,
			color-mix(in srgb, var(--bg) 89.6%, transparent) 36.8%,
			color-mix(in srgb, var(--bg) 95.1%, transparent) 39.8%,
			color-mix(in srgb, var(--bg) 98.7%, transparent) 43.0%,
			color-mix(in srgb, var(--bg) 100%, transparent) 46.0%
		);
	}
	.hint-blur {
		backdrop-filter: blur(6px);
		mask-image: linear-gradient(to bottom, transparent, black 46%);
	}
</style>
