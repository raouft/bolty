<!-- Single list row (mockup fd-list.jsx row): check · unread dot · sender · subject+snippet · date, or actions on hover -->
<script lang="ts">

	import type { Command, ThreadSummary } from "../core";
	import type { IconName } from "../icons";
	import { formatListDate } from "../workspace";
	import { tooltip } from "../tooltip.svelte";

	import Icon from "./Icon.svelte";
	import SenderAvatar from "./SenderAvatar.svelte";

	interface Props {
		thread: ThreadSummary;
		/** Position within the flat ordered list — echoed back through callbacks. */
		index: number;
		/** In the multi-selection. */
		selected?: boolean;
		/** The row above / below is selected too, so the selection block runs on without a corner. */
		selectedAbove?: boolean;
		selectedBelow?: boolean;
		/** The list cursor sits here: hover actions show only on its highlight. */
		cursor?: boolean;
		/** Any multi-select is active → checkbox stays visible. */
		selecting?: boolean;
		showAvatar?: boolean;
		onopen?: (index: number) => void;
		ontoggle?: (thread: ThreadSummary, index: number) => void;
		onrange?: (index: number) => void;
		onhover?: (index: number) => void;
		onaction?: (index: number, command: Command) => void;
	}

	let {
		thread,
		index,
		selected = false,
		selectedAbove = false,
		selectedBelow = false,
		cursor = false,
		selecting = false,
		showAvatar = false,
		onopen,
		ontoggle,
		onrange,
		onhover,
		onaction,
	}: Props = $props();

	const unread = $derived(thread.unread);
	const senderName = $derived(thread.sender.full_name || "Unknown");
	const dateText = $derived(formatListDate(thread.last_message_at));
	// Two senders share the one-avatar footprint, so names stay aligned.
	const avatars = $derived(thread.senders.slice(0, 2));

	// Draft rows have nothing to star, snooze or archive.
	const actionable = $derived(cursor && !selecting && !thread.draft_id);
	const actions: { command: Command; icon: IconName; label: string }[] = [
		{ command: "Star", icon: "star", label: "Star  S" },
		{ command: "Snooze", icon: "alarm", label: "Snooze  H" },
		{ command: "Archive", icon: "check", label: "Archive  E" },
	];

	function handleClick(event: MouseEvent) {
		if (event.shiftKey) {
			onrange?.(index);
			return;
		}
		if (event.metaKey || event.ctrlKey) {
			ontoggle?.(thread, index);
			return;
		}
		onopen?.(index);
	}

	function handleCheck(event: MouseEvent) {
		event.stopPropagation();
		ontoggle?.(thread, index);
	}

	// Keyboard activation for the a11y roles; list-level j/k/x/Enter shortcuts
	// remain the primary keyboard path (rows are tabindex=-1).
	function handleRowKey(event: KeyboardEvent) {
		if (event.key === "Enter" || event.key === " ") {
			event.preventDefault();
			onopen?.(index);
		}
	}

	function handleCheckKey(event: KeyboardEvent) {
		if (event.key === "Enter" || event.key === " ") {
			event.preventDefault();
			event.stopPropagation();
			ontoggle?.(thread, index);
		}
	}

</script>

<div
	class={[
		"group/row relative isolate grid cursor-pointer grid-cols-[190px_minmax(0,1fr)_64px] items-baseline gap-7 px-[clamp(32px,7vw,120px)] py-[11px]",
	]}
	role="button"
	tabindex="-1"
	onclick={handleClick}
	onkeydown={handleRowKey}
	onmouseenter={() => {
		onhover?.(index);
	}}
>
	<!-- Adjacent selected rows read as one rounded block, inset from both edges and around the checkboxes.
	     The cursor highlight is drawn once by ListView so it can glide between rows. -->
	{#if selected}
		<div
			class={[
				"pointer-events-none absolute inset-y-0 left-[calc(clamp(12px,3vw,72px)-12px)] right-[calc(clamp(32px,7vw,120px)-12px)] -z-10 bg-accent-soft",
				!selectedAbove && "rounded-t-[10px]",
				!selectedBelow && "rounded-b-[10px]",
			]}
			aria-hidden="true"
		></div>
	{/if}

	<!-- The whole gutter is a selection target, but hovering the row itself does
	     not reveal a checkbox. Once multi-select starts, every box stays visible. -->
	<div
		class="group/check absolute inset-y-0 left-0 w-[clamp(32px,7vw,120px)] outline-none"
		role="checkbox"
		aria-checked={selected}
		tabindex="-1"
		onclick={handleCheck}
		onkeydown={handleCheckKey}
	>
		<span
			class={[
				"absolute left-[clamp(12px,3vw,72px)] top-1/2 grid h-[15px] w-[15px] -translate-y-1/2 place-items-center rounded-[4px] border-[1.5px] text-white group-hover/check:opacity-100",
				selected || selecting ? "opacity-100" : "opacity-0",
			]}
			style:border-color={selected ? "var(--accent)" : "var(--line-2)"}
			style:background={selected ? "var(--accent)" : "var(--panel)"}
		>
			{#if selected}
				<Icon name="check" size={11} />
			{/if}
		</span>
	</div>

	<!-- Sender status sits outside the text column so every name stays aligned. -->
	<div class="relative min-w-0">
		{#if thread.starred || unread}
			<span
				class="absolute right-full top-1/2 mr-3 flex -translate-y-1/2 items-center"
				aria-hidden="true"
			>
				{#if thread.starred}
					<!-- The unread dot overlapping it cuts a 1px gap, whatever the row background. -->
					<span
						class="h-[7px] w-[7px] shrink-0 rounded-full bg-star"
						style:mask-image={unread ? "radial-gradient(circle at 7.5px 50%, transparent 4.5px, #000 5px)" : undefined}
					></span>
				{/if}
				{#if unread}
					<span
						class={["h-[7px] w-[7px] shrink-0 rounded-full bg-accent", thread.starred && "-ml-[3px]"]}
					></span>
				{/if}
			</span>
		{/if}
		<!-- Only the name aligns by baseline, so it sets the row's baseline; a logo <img> has none
		     and would otherwise lift the name off the subject's line. -->
		<span class="flex min-w-0 items-baseline gap-2.5">
			{#if showAvatar}
				<span class="relative size-[22px] shrink-0 self-center">
					{#if avatars.length > 1}
						<!-- The front avatar cuts a gap out of the back one, whatever the row background. -->
						<span class="absolute left-0 top-0 flex" style:mask-image="radial-gradient(circle at 14.5px 14.5px, transparent 9px, #000 9.5px)">
							<SenderAvatar name={avatars[0]!.full_name} email={avatars[0]!.email} size={15} />
						</span>
						<span class="absolute bottom-0 right-0 flex">
							<SenderAvatar name={avatars[1]!.full_name} email={avatars[1]!.email} size={15} />
						</span>
					{:else if !thread.draft_id}
						<span class="flex"><SenderAvatar name={senderName} email={thread.sender.email} /></span>
					{/if}
				</span>
			{/if}
			<span
				class="block truncate text-[14px]"
				style:font-weight={unread ? 600 : 450}
				style:color={unread ? "var(--ink)" : "var(--ink-2)"}
			>
				{#if thread.draft}
					<!-- An unsent reply takes the sender's place, like Superhuman. -->
					<span class="text-accent-2">Draft</span>{#if thread.draft_to || senderName} to {thread.draft_to || senderName}{/if}
				{:else}
					{senderName}
				{/if}
			</span>
		</span>
	</div>

	<!-- subject + snippet + chips -->
	<div class="flex min-w-0 items-baseline overflow-hidden text-[14px]">
		<span
			class="max-w-[46%] shrink-0 truncate tracking-[-0.1px]"
			style:font-weight={unread ? 600 : 500}
			style:color={unread ? "var(--ink)" : "var(--ink-2)"}
		>
			{thread.subject || (thread.draft_id ? "(no subject)" : "")}
		</span>
		<span class="ml-3 flex-1 truncate text-ink-4">{thread.snippet}</span>
		{#if thread.has_attachments}
			<Icon name="paperclip" size={12} class="ml-2 shrink-0 text-ink-4" />
		{/if}
		{#if thread.labels.length}
			<!-- Right-aligned chips, like Linear. Short of room, all but the last share what's left and
			     slide under the next; hovering gives them the snippet's room. -->
			<span class="ml-3 flex min-w-0 max-w-[40%] overflow-hidden transition-[max-width] duration-150 ease-out hover:max-w-full">
				{#each thread.labels as label, i (i)}
					<!-- The next chip starts at this slot's right edge and cuts a 2px gap out of this one,
					     whatever the row background; the mask reaches past the slot to where the chip may tuck. -->
					<span
						class="relative min-w-7 max-w-max flex-[1_1_0] last:min-w-0 last:flex-[0_1_auto]"
						style:mask={i < thread.labels.length - 1
							? "radial-gradient(circle at calc(100% - 26px) 50%, transparent 12px, #000 12.5px) 0 0 / calc(100% + 36px) 100% no-repeat border-box no-clip"
							: undefined}
					>
						<!-- Tinted with the label's own colour, opaque so a chip sliding under the next stays hidden. -->
						<span
							class={[
								"flex w-max rounded-full px-2 py-[2px] text-[12px] font-medium leading-4",
								// Reaching at most 24px under the next chip, so none peeks out past it.
								i < thread.labels.length - 1 ? "mr-1 max-w-[min(180px,calc(100%+24px))]" : "max-w-[min(180px,100%)]",
							]}
							style:background={`color-mix(in oklab, ${label.color ?? "var(--ink-4)"} 16%, var(--bg))`}
							style:color={`color-mix(in oklab, ${label.color ?? "var(--ink-4)"} 70%, var(--ink))`}
						>
							<span class="truncate">{label.name}</span>
						</span>
					</span>
				{/each}
			</span>
		{/if}
	</div>

	<!-- date; hovering the cursor row swaps in its actions (hidden while multi-selecting: the bulk bar acts then) -->
	<span class="relative flex min-h-[18px] items-center justify-end">
		<span
			class={[
				"text-right text-[11px] font-medium uppercase tracking-[0.45px] tabular-nums text-ink-4",
				actionable && "group-hover/row:invisible",
			]}
		>
			{dateText}
		</span>
		{#if actionable}
			<span class="absolute right-0 top-1/2 hidden -translate-y-1/2 items-center bg-bg-2 group-hover/row:flex">
				<span class="absolute right-full inset-y-0 w-6 bg-linear-to-r from-transparent to-bg-2"></span>
				{#each actions as action (action.command)}
					<button
						type="button"
						use:tooltip={action.label}
						aria-label={action.label.split("  ")[0]}
						class={[
							"grid size-7 place-items-center rounded-[7px] hover:bg-bg-3 active:scale-[0.97]",
							action.command === "Star" && thread.starred ? "text-star" : "text-ink-3 hover:text-ink",
						]}
						onclick={(event) => {
							event.stopPropagation();
							onaction?.(index, action.command);
						}}
					>
						<Icon name={action.command === "Star" && thread.starred ? "starfilled" : action.icon} size={16} />
					</button>
				{/each}
			</span>
		{/if}
	</span>
</div>
