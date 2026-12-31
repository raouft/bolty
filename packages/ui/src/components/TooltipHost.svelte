<!-- Draws the hovered control's tooltip (tooltip.svelte.ts; macOS: Tooltip.swift) -->
<script lang="ts">
	import { hideTooltip, tooltipState } from "../tooltip.svelte";

	const GAP = 6;
	let element = $state<HTMLElement>();
	let position = $state<{ x: number; y: number } | null>(null);

	$effect(() => {
		const shown = tooltipState.current;
		if (!shown || !element) {
			position = null;
			return;
		}
		const { width, height } = element.getBoundingClientRect();
		const { rect } = shown;
		if (shown.side === "right") {
			position = { x: rect.right + GAP, y: rect.top + rect.height / 2 - height / 2 };
			return;
		}
		// Below the control unless that runs off the window.
		const below = rect.bottom + GAP + height <= window.innerHeight - 4;
		position = {
			x: Math.min(Math.max(rect.left + rect.width / 2 - width / 2, 6), window.innerWidth - width - 6),
			y: below ? rect.bottom + GAP : rect.top - GAP - height,
		};
	});

	$effect(() => {
		// Scrolling or typing moves things out from under the tooltip.
		window.addEventListener("scroll", hideTooltip, true);
		window.addEventListener("keydown", hideTooltip, true);
		window.addEventListener("blur", hideTooltip);
		return () => {
			window.removeEventListener("scroll", hideTooltip, true);
			window.removeEventListener("keydown", hideTooltip, true);
			window.removeEventListener("blur", hideTooltip);
		};
	});
</script>

{#if tooltipState.current}
	<div
		bind:this={element}
		role="tooltip"
		class="pointer-events-none fixed left-0 top-0 z-[500] flex items-center gap-2 whitespace-pre rounded-[7px] border border-line-2 bg-panel px-2 py-1 font-sans text-[12px] font-medium shadow-[0_4px_16px_oklch(0_0_0/0.18)]"
		style:transform={position ? `translate(${position.x}px, ${position.y}px)` : undefined}
		style:visibility={position ? "visible" : "hidden"}
		style:animation="tooltip-in 100ms ease-out"
	>
		<span class="text-ink-2">{tooltipState.current.label}</span>
		{#if tooltipState.current.key}<span class="text-ink-4">{tooltipState.current.key}</span>{/if}
	</div>
{/if}

<style>
	@keyframes -global-tooltip-in {
		from {
			opacity: 0;
		}
	}
</style>
