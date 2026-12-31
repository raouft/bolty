<!-- Where the link under the pointer goes, for windows without the browser's own status bar (macOS: Tooltip.swift `LinkStatus`) -->
<script lang="ts">
	import { fade } from "svelte/transition";

	let { url }: { url: string } = $props();
</script>

{#if url}
	<div
		aria-hidden="true"
		transition:fade={{ duration: 100 }}
		class="pointer-events-none absolute bottom-2 left-2 z-50 max-w-[min(640px,calc(100%-16px))] truncate rounded-[7px] border border-line-2 bg-panel px-2 py-1 font-sans text-[12px] font-medium text-ink-2 shadow-[0_4px_16px_oklch(0_0_0/0.18)]"
	>
		{url}
	</div>
{/if}
