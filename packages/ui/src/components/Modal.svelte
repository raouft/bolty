<!-- Shared modal chrome: dim backdrop + rounded panel + icon header — matches SnoozeDialog / fd-overlays.jsx -->
<script lang="ts">
	import type { Snippet } from "svelte";

	import type { IconName } from "../icons";
	import { tooltip } from "../tooltip.svelte";

	import Icon from "./Icon.svelte";

	interface Props {
		icon: IconName;
		title: string;
		/** Panel width in px. */
		width?: number;
		onclose: () => void;
		/** Optional extra header content (right side). */
		header?: Snippet;
		children: Snippet;
	}

	let { icon, title, width = 400, onclose, header, children }: Props = $props();

	function onkeydown(event: KeyboardEvent) {
		if (event.key === "Escape") {
			event.stopPropagation();
			onclose();
		}
	}
</script>

<svelte:window {onkeydown} />

<div
	class="fixed inset-0 z-[200] grid justify-items-center pt-[16vh]"
	style="background: oklch(0.22 0.008 60 / 0.35); place-items: flex-start center;"
	onclick={onclose}
	role="presentation"
>
	<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
	<div
		class="overflow-hidden rounded-[12px] border border-line bg-panel font-sans"
		style="width: {width}px; box-shadow: 0 24px 60px oklch(0.2 0.01 60 / 0.2);"
		onclick={(event) => event.stopPropagation()}
	>
		<div class="flex items-center gap-3 border-b border-line px-[18px] py-3.5">
			<Icon name={icon} size={16} class="text-ink-3" />
			<span class="flex-1 text-[13px] font-medium text-ink">{title}</span>
			{@render header?.()}
			<button
				type="button"
				onclick={onclose}
				class="grid size-6 place-items-center rounded-[6px] text-ink-4 hover:bg-bg-2 hover:text-ink"
				aria-label="Close"
				use:tooltip={"Close  Esc"}
			>
				<Icon name="close" size={13} />
			</button>
		</div>

		{@render children()}
	</div>
</div>
