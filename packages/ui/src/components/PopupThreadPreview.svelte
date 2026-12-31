<!-- Toolbar popup: read one thread in place, with the same quick actions as the list -->
<script lang="ts">
	import { SvelteMap } from "svelte/reactivity";
	import type { ThreadDetail, ThreadSummary } from "../core";
	import { formatMessageTime, MessageFolds } from "../workspace";
	import { tooltip } from "../tooltip.svelte";

	import EmailBodyFrame from "./email-body-frame.svelte";
	import Icon from "./Icon.svelte";
	import LinkStatus from "./LinkStatus.svelte";

	interface Props {
		thread: ThreadSummary;
		detail: ThreadDetail | null;
		dark: boolean;
		blockTrackers: boolean;
		onback: () => void;
		onarchive: () => void;
		ontrash: () => void;
		onunread: () => void;
	}

	let { thread, detail, dark, blockTrackers, onback, onarchive, ontrash, onunread }: Props = $props();

	// Same collapsing as the app's reader: earlier messages close, and long runs of them fold into one line.
	const reading = new MessageFolds(() => detail);
	const trashed = $derived(new Set(detail?.trashed_message_ids ?? []));
	// Chrome names links in its tabs, but not in the popup.
	let hoveredLink = $state("");
	const canvases = new SvelteMap<string, "light" | "dark">();
	const actionClass = "grid size-9 place-items-center rounded-lg text-ink-3 hover:bg-bg-2 hover:text-ink";
</script>

<div class="relative flex min-h-0 flex-1 flex-col">
	<div class="flex items-center gap-1 border-b border-line px-2 py-1.5">
		<button type="button" class={actionClass} use:tooltip={"Back  Esc"} aria-label="Back" onclick={onback}>
			<Icon name="chevron" size={17} class="rotate-180" />
		</button>
		<span class="flex-1"></span>
		<button type="button" class={actionClass} use:tooltip={"Archive  E"} aria-label="Archive" onclick={onarchive}>
			<Icon name="archive" size={18} />
		</button>
		<button type="button" class={actionClass} use:tooltip={"Delete  #"} aria-label="Delete" onclick={ontrash}>
			<Icon name="trash" size={18} />
		</button>
		<button type="button" class={actionClass} use:tooltip={"Mark as unread  U"} aria-label="Mark as unread" onclick={onunread}>
			<Icon name="mailunread" size={18} />
		</button>
	</div>

	<div class="min-h-0 flex-1 overflow-y-auto px-5 pb-6 pt-4">
		<h1 class="m-0 text-[19px] font-medium leading-snug text-ink">{thread.subject || "(no subject)"}</h1>

		{#if detail}
			{#each detail.messages as message, index (reading.keyOf(message.id))}
				{@const parts = message.from_parts}
				{@const open = reading.openIds.has(message.id)}
				{@const newest = message.id === reading.newestId}
				{#if reading.folds.hidden.has(index)}
					{#if reading.folds.starts.has(index)}
						<button
							type="button"
							onclick={() => reading.showAll()}
							class="group mt-2 flex w-full items-center gap-3 py-2 text-[12.5px] font-medium text-ink-4 transition-colors duration-100 hover:text-ink-2 motion-reduce:transition-none"
						>
							<span class="h-px flex-1 bg-line transition-colors duration-100 group-hover:bg-line-2"></span>
							Show {reading.folds.starts.get(index)} more messages
							<span class="h-px flex-1 bg-line transition-colors duration-100 group-hover:bg-line-2"></span>
						</button>
					{/if}
				{:else if !open && trashed.has(message.id)}
					<button type="button" onclick={() => reading.toggle(message.id)} class="mt-2 block w-full py-2 text-left text-[13.5px] text-ink-4">
						This message was moved to Trash. <span class="text-accent hover:underline">Show message.</span>
					</button>
				{:else if !open}
					<button
						type="button"
						onclick={() => reading.toggle(message.id)}
						use:tooltip={"Show message"}
						class="-mx-2.5 mt-2 flex w-[calc(100%+20px)] min-w-0 items-baseline gap-3 rounded-lg px-2.5 py-2 text-left hover:bg-bg-2"
					>
						<span class="w-28 shrink-0 truncate text-[14px] font-semibold text-ink-2">{parts.full_name || parts.email}</span>
						<span class="min-w-0 flex-1 truncate text-[13.5px] text-ink-3">{message.snippet}</span>
						<time class="shrink-0 text-[12px] text-ink-4">{formatMessageTime(message)}</time>
					</button>
				{:else}
					<article class="mt-5">
						<!-- Clicking an earlier message's header collapses it; the newest stays open. -->
						<div
							class={"mb-3 flex min-w-0 items-baseline gap-2 aria-disabled:cursor-default"}
							role="button"
							tabindex={newest ? -1 : 0}
							aria-disabled={newest}
							onclick={() => !newest && reading.toggle(message.id)}
							onkeydown={(event) => {
								if (!newest && (event.key === "Enter" || event.key === " ")) {
									event.preventDefault();
									reading.toggle(message.id);
								}
							}}
						>
							<span class="shrink-0 text-[14px] font-semibold text-ink">{parts.full_name || parts.email}</span>
							{#if parts.full_name && parts.email}
								<span class="min-w-0 truncate text-[12.5px] text-ink-4">{parts.email}</span>
							{/if}
							<time class="ml-auto shrink-0 text-[12px] text-ink-4">{formatMessageTime(message)}</time>
						</div>
						<div class={["overflow-hidden rounded-xl", canvases.get(message.id) === "light" ? "bg-white" : "bg-bg-2"]}>
							<EmailBodyFrame
								title={`Message from ${parts.full_name || parts.email}`}
								html={message.body_html}
								text={message.body_text}
								mode={message.has_html ? "html" : "plain"}
								appearance={dark ? "dark" : "light"}
								accountId={message.account_id}
								messageId={message.id}
								{blockTrackers}
								threadId={message.thread_id}
								attachments={message.attachments}
								oncanvas={(canvas) => canvases.set(message.id, canvas)}
								onhoverlink={(url) => (hoveredLink = url)}
							/>
						</div>
					</article>
				{/if}
			{/each}
		{/if}
	</div>
	<LinkStatus url={hoveredLink} />
</div>
