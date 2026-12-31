<!-- Full-bleed loading screen: an account's first sync, app start, and an empty list still loading -->
<script lang="ts">
	import type { BootstrapPhase } from "../core";
	import Backdrop from "./Backdrop.svelte";

	interface Props {
		phase?: BootstrapPhase | null;
		/** Overrides the phase's message. */
		label?: string;
		/** Fills its container instead of the window, fading in late so quick loads never flash it. */
		contained?: boolean;
	}

	let { phase, label, contained = false }: Props = $props();

	const messages: Record<BootstrapPhase, string> = {
		connecting: "Connecting to Gmail",
		"syncing-labels": "Fetching your folders",
		"loading-inbox": "Fetching your emails",
		"opening-workspace": "Opening your inbox",
		backfilling: "Fetching your emails",
	};
	const message = $derived(label ?? (phase ? messages[phase] : "Loading your inbox"));
</script>

<div
	class={contained ? "absolute inset-0" : "fixed inset-0 z-30"}
	style:animation={contained ? "loading-in 200ms ease-out 300ms both" : undefined}
>
	<Backdrop class="absolute inset-0">
		<div class="mt-4 flex items-center gap-2.5 text-[15px] font-medium tracking-[0.2px] [text-shadow:0_1px_12px_rgb(0_0_0/0.45)]">
			<span>{message}</span>
			<span class="loading-dots flex gap-1" aria-hidden="true">
				<span></span><span></span><span></span>
			</span>
		</div>
	</Backdrop>
	<span class="sr-only" role="status">{message}</span>
</div>

<style>
	@keyframes -global-loading-in {
		from {
			opacity: 0;
		}
	}
</style>
