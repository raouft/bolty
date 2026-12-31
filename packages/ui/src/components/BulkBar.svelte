<!-- Floating multi-select actions (macOS: Overlays.swift BulkBar); shortcuts live in the tooltips. -->
<script lang="ts">
	import type { IconName } from "../icons";
	import { settle } from "../motion";
	import { tooltip } from "../tooltip.svelte";

	import Icon from "./Icon.svelte";

	interface Props {
		count: number;
		/** Nothing selected is unread, so the read toggle marks unread instead. */
		allRead: boolean;
		onarchive: () => void;
		onmarkread: () => void;
		onmarkunread: () => void;
		onsnooze: () => void;
		ondelete: () => void;
		onstar: () => void;
		onclear: () => void;
	}

	let { count, allRead, onarchive, onmarkread, onmarkunread, onsnooze, ondelete, onstar, onclear }: Props = $props();

	const actions: { icon: IconName; label: string; key: string; run: () => void }[] = $derived([
		{ icon: "archive", label: "Archive", key: "E", run: onarchive },
		allRead
			? { icon: "mailunread", label: "Mark as unread", key: "U", run: onmarkunread }
			: { icon: "mailread", label: "Mark as read", key: "M", run: onmarkread },
		{ icon: "clock", label: "Snooze", key: "H", run: onsnooze },
		{ icon: "trash", label: "Delete", key: "#", run: ondelete },
		{ icon: "star", label: "Star", key: "S", run: onstar },
	]);

	const buttonClass =
		"grid h-8 w-[34px] place-items-center rounded-[8px] text-ink-2 hover:bg-bg-3 hover:text-ink active:scale-[0.97]";
</script>

{#if count > 0}
	<div
		transition:settle={{ from: 0.92, enter: 280, leave: 150 }}
		class="flex items-center gap-0.5 rounded-[14px] border border-line-2 bg-bg-2 p-1.5 font-sans"
		style="box-shadow: 0 12px 32px oklch(0.15 0.01 60 / 0.28);"
	>
		<span class="px-2.5 text-[13px] font-medium tabular-nums text-ink">{count} selected</span>
		<span class="mx-1 h-5 w-px bg-line-2"></span>
		{#each actions as action (action.label)}
			<button type="button" onclick={action.run} use:tooltip={`${action.label}  ${action.key}`} aria-label={action.label} class={buttonClass}>
				<Icon name={action.icon} size={17} />
			</button>
		{/each}
		<span class="mx-1 h-5 w-px bg-line-2"></span>
		<button type="button" onclick={onclear} use:tooltip={"Clear selection  Esc"} aria-label="Clear selection" class={buttonClass}>
			<Icon name="close" size={15} />
		</button>
	</div>
{/if}
